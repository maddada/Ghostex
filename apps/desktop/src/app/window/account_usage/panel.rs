use super::super::resources_style::{
    RESOURCE_CONTROL_RADIUS, RESOURCE_PANEL_RADIUS, resource_header, resource_panel_frame,
};
use super::{data::*, style::*};
use crate::app::titlebar::account_usage::popup_account;
use crate::*;
use gpui::{SharedString, img};
use gpui_component::scroll::Scrollbar;
use serde_json::Value;
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

pub(crate) struct AccountUsagePanel {
    pub(super) main_app: gpui::WeakEntity<GhostexGpuiApp>,
    pub(super) id: ExtensionId,
    pub(super) account: Value,
    pub(super) palette: Palette,
    pub(super) models_open: bool,
    pub(super) resets_open: bool,
    /// The reset awaiting the inline "Use this reset?" confirmation, by `credit_keys` key.
    pub(super) confirming: Option<String>,
    pub(super) claiming: Option<String>,
    /// Resets claimed from this panel, hidden until the post-claim account refresh arrives.
    pub(super) claimed: HashSet<String>,
    /// The last claim's `(outcome, message)`, shown above the reset list.
    pub(super) banner: Option<(String, String)>,
    /// Refresh now is reading the account's usage.
    refreshing: bool,
    /// One idempotency key per reset, minted when it first enters confirmation and reused for every retry, so a retried claim can never spend a second reset.
    request_ids: HashMap<String, String>,
    pub(super) model_focus: FocusHandle,
    pub(super) reset_focus: FocusHandle,
    pub(super) confirm_focus: FocusHandle,
    focus: FocusHandle,
    scroll: ScrollHandle,
    /// The panel height last sent to the main window to fit the popup to.
    reported_height: Rc<Cell<f32>>,
    /// The popup has its measured size and place, so it shows (it opens invisible).
    revealed: bool,
    reveal: Option<gpui::Task<()>>,
    /// The Available resets list's fold, on the sidebar's Collapse animation clock.
    pub(super) resets_fold: crate::fold_motion::FoldMotion,
    /// The sidebar's Collapse animation time when the popup opened. Kept here so opening or
    /// closing the list never reads the app, which may be the one updating this panel (Escape
    /// from the main window, CDXC:Titlebar 2026-12-11 on `forward_account_usage_key`).
    fold_duration: Duration,
    /// The list's own height, the height the fold shows now, and the body's laid-out height,
    /// each from the last prepaint.
    fold_natural: Rc<Cell<f32>>,
    fold_shown: Rc<Cell<f32>>,
    body_height: Rc<Cell<f32>>,
    /// The scroll area's height this frame, which the fold fills while it moves.
    viewport: f32,
    logo: Arc<gpui::Image>,
    pub(super) now: i64,
    tick: gpui::Task<()>,
}

impl AccountUsagePanel {
    pub(crate) fn new(
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        id: ExtensionId,
        account: Value,
        fold_duration: Duration,
        cx: &mut gpui::Context<Self>,
    ) -> Self {
        let provider = super::provider::UsageProvider::of(&account);
        let tick = Self::start_tick(cx);
        Self {
            main_app,
            id,
            account: popup_account(&account),
            palette: Palette::new(provider),
            models_open: false,
            resets_open: false,
            revealed: false,
            reveal: None,
            resets_fold: crate::fold_motion::FoldMotion::settled(true),
            fold_duration,
            fold_natural: Rc::new(Cell::new(0.0)),
            fold_shown: Rc::new(Cell::new(0.0)),
            body_height: Rc::new(Cell::new(0.0)),
            viewport: 0.0,
            confirming: None,
            claiming: None,
            claimed: HashSet::new(),
            banner: None,
            refreshing: false,
            request_ids: HashMap::new(),
            model_focus: cx.focus_handle().tab_index(0),
            reset_focus: cx.focus_handle().tab_index(0),
            confirm_focus: cx.focus_handle().tab_index(0),
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            reported_height: Rc::new(Cell::new(0.0)),
            logo: provider.logo(),
            now: now(),
            tick,
        }
    }

    /// Keeps "Updated 15s ago" and the reset countdowns current, waking only when the age's words
    /// can change. Dropped with the panel, and replaced when a new reading arrives so a long wait
    /// doesn't hold "Updated just now" still.
    fn start_tick(cx: &mut gpui::Context<Self>) -> gpui::Task<()> {
        cx.spawn(async move |this, cx| {
            loop {
                let Ok(delay) = this.read_with(cx, |this, _| {
                    next_age_tick(text(&this.account, "usageUpdatedAt"), now())
                }) else {
                    break;
                };
                cx.background_executor()
                    .timer(Duration::from_millis(delay))
                    .await;
                if this
                    .update(cx, |this, cx| {
                        this.now = now();
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
    }

    pub(crate) fn focus(&self, window: &mut Window, cx: &mut App) {
        self.focus.focus(window, cx);
    }

    pub(crate) fn update_account(&mut self, account: Value, cx: &mut gpui::Context<Self>) {
        let stamp_changed = account["usageUpdatedAt"] != self.account["usageUpdatedAt"];
        self.account = popup_account(&account);
        self.now = now();
        if stamp_changed {
            self.tick = Self::start_tick(cx);
        }
        if self.claiming.is_none() {
            self.claimed.clear();
        }
        if let Some(key) = &self.confirming
            && !credit_keys(&self.account).iter().any(|(k, _)| k == key)
        {
            self.confirming = None;
        }
        cx.notify();
    }

    pub(crate) fn dismiss_reset_menu(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.resets_open {
            return false;
        }
        if self.claiming.is_some() {
            return true;
        }
        if self.confirming.take().is_some() {
            cx.notify();
            return true;
        }
        self.set_resets_open(false, cx);
        self.reset_focus.focus(window, cx);
        true
    }

    pub(super) fn toggle_models(&mut self, cx: &mut gpui::Context<Self>) {
        self.models_open = !self.models_open;
        self.set_resets_open(false, cx);
        cx.notify();
    }

    pub(super) fn toggle_resets(&mut self, cx: &mut gpui::Context<Self>) {
        self.set_resets_open(!self.resets_open, cx);
    }

    /// Opens or closes the Available resets list on the sidebar's fold motion (Collapse animation
    /// speed, none under Reduce Motion).
    fn set_resets_open(&mut self, open: bool, cx: &mut gpui::Context<Self>) {
        if self.resets_open == open {
            return;
        }
        self.resets_open = open;
        self.resets_fold.fold_to(!open, self.fold_duration);
        cx.notify();
    }

    /// The Available resets list inside its fold.
    ///
    /// CDXC:AgentProviders 2026-11-11 DECISION:
    /// User: "animation when i click this is super jerky please fix". The card sits above the tile,
    /// so opening the list grows the popup upward. The card used to grow at once while the window
    /// caught up a frame or more later, so everything under the list jumped on every frame. Now the
    /// fold's clock (fold_motion.rs, the sidebar's Collapse animation timing) sets the window's
    /// height each frame, and the list shows exactly the room the window has, fading with the
    /// fold, so nothing is drawn ahead of the window or at full size first.
    pub(super) fn render_resets_fold(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let natural = self.fold_natural.clone();
        let shown = self.fold_shown.clone();
        let panel = cx.entity().downgrade();
        let mut wrapper = div()
            .relative()
            .w_full()
            .flex_shrink_0()
            .on_children_prepainted(move |bounds, _, cx| {
                if let Some(bounds) = bounds.iter().find(|_| true) {
                    let height = bounds.size.height.as_f32();
                    if (natural.get() - height).abs() > 0.5 {
                        natural.set(height);
                        let _ = panel.update(cx, |_, cx| cx.notify());
                    }
                }
            });
        if self.resets_fold.animating() {
            let base = self.body_height.get() - self.fold_shown.get();
            let visible = (self.viewport - base).clamp(0.0, self.fold_natural.get());
            wrapper = wrapper
                .h(px(visible))
                .overflow_hidden()
                .opacity(self.resets_fold.fraction());
        }
        wrapper
            .child(
                v_flex()
                    .w_full()
                    .flex_shrink_0()
                    .child(self.render_resets(cx)),
            )
            .child(
                gpui::canvas(
                    move |bounds, _, _| shown.set(bounds.size.height.as_f32()),
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
            .into_any_element()
    }

    pub(super) fn confirm_reset(
        &mut self,
        key: String,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.claiming.is_some() || self.account["status"] != "ready" {
            return;
        }
        self.request_ids
            .entry(key.clone())
            .or_insert_with(|| uuid::Uuid::new_v4().to_string());
        self.confirming = Some(key);
        self.banner = None;
        self.confirm_focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn cancel_reset(&mut self, cx: &mut gpui::Context<Self>) {
        self.confirming = None;
        cx.notify();
    }

    pub(super) fn claim_reset(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(key) = self.confirming.take() else {
            return;
        };
        let (Some(credit_id), Some(request_id)) = (
            credit_keys(&self.account)
                .into_iter()
                .find(|(k, _)| *k == key)
                .map(|(_, credit)| text(credit, "id").to_string()),
            self.request_ids.get(&key).cloned(),
        ) else {
            cx.notify();
            return;
        };
        self.claiming = Some(key);
        cx.notify();
        let (id, app, panel) = (self.id, self.main_app.clone(), cx.entity().downgrade());
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.redeem_account_reset(id.as_str(), credit_id, request_id, panel, cx);
            });
        });
    }

    pub(crate) fn finish_claim(
        &mut self,
        outcome: &str,
        message: String,
        cx: &mut gpui::Context<Self>,
    ) {
        if let Some(key) = self.claiming.take()
            && matches!(outcome, "success" | "noCredit")
        {
            self.request_ids.remove(&key);
            self.claimed.insert(key);
        }
        let message = if message.is_empty() {
            "Couldn't use the reset. Please try again.".to_string()
        } else {
            message
        };
        self.banner = Some((outcome.to_string(), message));
        cx.notify();
    }

    /// Notifications' title row: logo, "Claude usage" and the account badge, then the two link
    /// cells the panel's bottom buttons used to be, divided by the header's hairlines.
    fn render_header(&self) -> AnyElement {
        let p = self.palette;
        let provider = p.provider.name();
        let indicator = badge(&self.account);
        let links = p.provider.links();
        resource_header()
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .items_center()
                    .gap(px(7.0))
                    .pl(px(12.0))
                    .pr(px(8.0))
                    .text_size(px(13.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(chrome_ink().opacity(0.96))
                    .child(img(self.logo.clone()).flex_shrink_0().size(px(16.0)))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(format!("{provider} usage")),
                    )
                    .when_some(indicator, |this, indicator| {
                        this.child(
                            div()
                                .flex_shrink_0()
                                .h(px(16.0))
                                .px(px(5.0))
                                .rounded(px(RESOURCE_CONTROL_RADIUS))
                                .border_1()
                                .border_color(chrome_ink().opacity(0.18))
                                .text_size(px(11.0))
                                .line_height(px(14.0))
                                .text_color(chrome_ink().opacity(0.80))
                                .child(indicator),
                        )
                    }),
            )
            .children(self.header_cells(links))
            .into_any_element()
    }

    /// The header's action cells: Status and Dashboard where the provider has them, and for a
    /// usage-only account a Settings cell that opens it in Settings > Accounts.
    ///
    /// CDXC:AgentProviders 2026-11-11 DECISION:
    /// User: "clicking on gemini shows the settings dialog. pls fix make it show a new pop up but should have the 4 sliders in settings there and few details. same for cursor". A usage-only meter opens this popup, with a small way into the account's Settings.
    fn header_cells(&self, links: Option<[&'static str; 2]>) -> Vec<AnyElement> {
        type Run = std::rc::Rc<dyn Fn(&mut App)>;
        let mut cells: Vec<(&'static str, &'static str, bool, Run)> = Vec::new();
        for ((id, title), url) in [
            ("account-usage-status", "Status"),
            ("account-usage-dashboard", "Dashboard"),
        ]
        .into_iter()
        .zip(links.into_iter().flatten())
        {
            let run: Run = std::rc::Rc::new(move |_| {
                let _ = gpui_open_external_http_url(url);
            });
            cells.push((id, title, true, run));
        }
        if self.palette.provider.usage_only() {
            let (id, app, account) = (
                self.id,
                self.main_app.clone(),
                text(&self.account, "id").to_string(),
            );
            let run: Run = std::rc::Rc::new(move |cx: &mut App| {
                let (app, account) = (app.clone(), account.clone());
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.open_accounts_from_usage_popup(id, Some(account), None, cx);
                    });
                });
            });
            cells.push(("account-usage-settings", "Settings", false, run));
        }
        let count = cells.len();
        cells
            .into_iter()
            .enumerate()
            .map(|(index, (id, title, external, run))| {
                let key_run = run.clone();
                // Notifications' header action cell, with its arrow after the label.
                h_flex()
                    .id(id)
                    .tab_index(0)
                    .when(index + 1 == count, |this| {
                        this.rounded_tr(px(RESOURCE_PANEL_RADIUS - 1.0))
                    })
                    .h_full()
                    .flex_shrink_0()
                    .px(px(11.0))
                    .items_center()
                    .gap(px(4.0))
                    .border_l_1()
                    .border_color(chrome_ink().opacity(0.12))
                    .whitespace_nowrap()
                    .text_size(px(TITLEBAR_POPUP_READING_HEADER_BUTTON_TEXT_SIZE))
                    .text_color(chrome_ink().opacity(0.78))
                    .cursor_pointer()
                    .hover(|this| {
                        this.bg(chrome_ink().opacity(0.14))
                            .text_color(chrome_ink().opacity(0.94))
                    })
                    .focus_visible(|this| this.bg(chrome_ink().opacity(0.14)))
                    .on_click(move |_, _, cx| run(cx))
                    .on_key_down(move |event, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            key_run(cx);
                        }
                    })
                    .child(title)
                    .when(external, |this| {
                        this.child(titlebar_svg_icon(
                            "titlebar/arrow-up-right.svg",
                            TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE - 3.0,
                            chrome_ink().opacity(0.78).into(),
                        ))
                    })
                    .into_any_element()
            })
            .collect()
    }

    /// The account's section label: "THIS ACCOUNT", its email when the badge doesn't already
    /// name it, and Live limits (Last known when stale) with the reading's time as its tooltip.
    fn render_account_label(&self, cx: &mut gpui::Context<Self>) -> AnyElement {
        let p = self.palette;
        // CDXC:AgentProviders 2026-10-31 DECISION:
        // User: "please dont say live limits here, isntead just show updated how long ago (15 seconds ago etc). keep it short tho (not full actual time etc)". The row names the reading's age, so the clock-time tooltip goes. This keeps the 2026-10-11 rule that the card must not contradict itself: when gxserver marks the reading stale (refreshing has failed since it was taken) the same words show in amber.
        let color = if self.account["usageStale"] == true {
            amber()
        } else {
            p.accent_text
        };
        let age = if self.refreshing {
            "Refreshing…".to_string()
        } else {
            updated_age(text(&self.account, "usageUpdatedAt"), self.now)
        };
        let reading = h_flex()
            .id("account-usage-refresh")
            .flex_shrink_0()
            .items_center()
            .gap(px(5.0))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .child(div().size(px(6.0)).rounded_full().bg(color))
            .child(age);
        // Refresh now (CDXC:AgentProviders 2026-11-13 in server/src/accounts/usage_screen.rs): a
        // Claude account's limits are read off Claude Code's own usage screen, a Codex account's
        // from its usage service.
        // A hub account is read by the hub's computer every two minutes; it has no Refresh now.
        // The Antigravity entry has one (Q187: "if i hit refresh in the usage pop up also refresh
        // the usage"); gxserver reads agy again at most once a minute.
        let refreshable = (!self.palette.provider.usage_only()
            || self.palette.provider == super::provider::UsageProvider::Antigravity)
            && self.account["hub"] != true
            && self.account["registered"] == true
            && self.account["status"] != "disabled";
        let reading = if refreshable && !self.refreshing {
            reading
                .rounded(px(RESOURCE_CONTROL_RADIUS))
                .cursor_pointer()
                .hover(move |this| this.text_color(p.ink))
                .tooltip(|window, cx| Tooltip::new("Refresh now").build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.refresh_now(cx);
                }))
                .child(titlebar_svg_icon(
                    "titlebar/rotate-clockwise.svg",
                    11.0,
                    color.opacity(0.85),
                ))
                .into_any_element()
        } else {
            reading.into_any_element()
        };
        section_label(account_section_title(&self.account))
            .child(reading)
            .into_any_element()
    }

    /// Reads the account's usage again now, on its own computer's gxserver.
    fn refresh_now(&mut self, cx: &mut gpui::Context<Self>) {
        if self.refreshing {
            return;
        }
        self.refreshing = true;
        cx.notify();
        let (id, app, panel) = (self.id, self.main_app.clone(), cx.entity().downgrade());
        cx.defer(move |cx| {
            let _ = app.update(cx, |app, cx| {
                app.refresh_account_usage_now(id.as_str(), cx, move |cx| {
                    let _ = panel.update(cx, |panel, cx| panel.finish_refresh(cx));
                });
            });
        });
    }

    pub(crate) fn finish_refresh(&mut self, cx: &mut gpui::Context<Self>) {
        self.refreshing = false;
        cx.notify();
    }

    /// The amber line under the account's card, Notifications' offline notice with its button.
    fn render_notice(&self, notice: AccountNotice) -> AnyElement {
        let color = amber();
        let p = self.palette;
        h_flex()
            .w_full()
            .mt(px(NOTICE_GAP))
            .px(px(9.0))
            .py(px(7.0))
            .gap(px(8.0))
            .items_center()
            .rounded(px(RESOURCE_CONTROL_RADIUS))
            .border_1()
            .border_color(color.opacity(0.30))
            .bg(color.opacity(0.10))
            .text_size(px(12.0))
            .line_height(px(NOTICE_LINE))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(color.opacity(0.85))
                    .child(notice.message),
            )
            .when_some(notice.button, |this, button| {
                let run = {
                    let reconnect = button.reconnect.clone();
                    let (id, app) = (self.id, self.main_app.clone());
                    std::rc::Rc::new(move |cx: &mut App| {
                        let (reconnect, app) = (reconnect.clone(), app.clone());
                        cx.defer(move |cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.open_accounts_from_usage_popup(id, reconnect, None, cx);
                            });
                        });
                    })
                };
                let key_run = run.clone();
                this.child(
                    p.control("account-usage-notice-action")
                        .tab_index(0)
                        .focus_visible(|this| this.shadow(focus_ring()))
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            run(cx);
                        })
                        .on_key_down(move |event, _, cx| {
                            if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                                cx.stop_propagation();
                                key_run(cx);
                            }
                        })
                        .child(button.label),
                )
            })
            .into_any_element()
    }

    /// The sign-in banner at the top: a row per computer the account is signed out on, each with
    /// its Sign in again, then where it is fine.
    fn render_sign_in_banner(&self, banner: SignInBanner) -> AnyElement {
        let color = amber();
        let p = self.palette;
        let warning = !banner.signed_out.is_empty();
        // "Don't use <place>" and Undo: the flag on the account's own computer.
        let ignore = |row: &SignedOutRow, ignored: bool| {
            let app = self.main_app.clone();
            let account = row.account.clone().unwrap_or_default();
            let machine = row.machine.clone().unwrap_or_else(|| "local".into());
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                cx.stop_propagation();
                let (app, account, machine) = (app.clone(), account.clone(), machine.clone());
                cx.defer(move |cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.set_account_sign_in_ignored(account, machine, ignored, cx);
                    });
                });
            }
        };
        let ignored_rows = banner
            .ignored
            .iter()
            .map(|row| {
                h_flex()
                    .w_full()
                    .gap(px(6.0))
                    .items_center()
                    .text_color(chrome_ink().opacity(0.70))
                    .child(div().min_w_0().child(row.message.clone()))
                    .child("·")
                    .child(
                        div()
                            .id(SharedString::from(format!(
                                "account-usage-sign-in-undo-{}",
                                row.key
                            )))
                            .flex_shrink_0()
                            .cursor_pointer()
                            .text_color(chrome_ink().opacity(0.90))
                            .hover(|this| this.underline())
                            .on_click(ignore(row, false))
                            .child(ghostex_i18n::tr("Undo")),
                    )
            })
            .collect::<Vec<_>>();
        let rows = banner.signed_out.into_iter().map(|row| {
            let dismiss = ignore(&row, true);
            let dismiss_words: SharedString = format!(
                "Don't use {}: hides this until it signs in there",
                row.place
            )
            .into();
            let run = {
                let (id, app) = (self.id, self.main_app.clone());
                let (account, machine) = (row.account, row.machine);
                std::rc::Rc::new(move |cx: &mut App| {
                    let (app, account, machine) = (app.clone(), account.clone(), machine.clone());
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.open_accounts_from_usage_popup(id, account, machine, cx);
                        });
                    });
                })
            };
            let key_run = run.clone();
            h_flex()
                .w_full()
                .gap(px(8.0))
                .items_center()
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .child(row.message),
                )
                .child(
                    p.control(SharedString::from(format!(
                        "account-usage-sign-in-{}",
                        row.key
                    )))
                    .tab_index(0)
                    .focus_visible(|this| this.shadow(focus_ring()))
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        run(cx);
                    })
                    .on_key_down(move |event, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            key_run(cx);
                        }
                    })
                    .child(ghostex_i18n::tr("Sign in again")),
                )
                .child(
                    div()
                        .id(SharedString::from(format!(
                            "account-usage-sign-in-ignore-{}",
                            row.key
                        )))
                        .flex_shrink_0()
                        .size(px(CONTROL_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(RESOURCE_CONTROL_RADIUS))
                        .cursor_pointer()
                        .hover(|this| this.bg(chrome_ink().opacity(0.12)))
                        .tooltip(move |window, cx| {
                            Tooltip::new(dismiss_words.clone()).build(window, cx)
                        })
                        .on_click(dismiss)
                        .child(titlebar_svg_icon(
                            "titlebar/x.svg",
                            12.0,
                            chrome_ink().opacity(0.70).into(),
                        )),
                )
        });
        v_flex()
            .w_full()
            .mb(px(NOTICE_GAP))
            .px(px(9.0))
            .py(px(7.0))
            .gap(px(5.0))
            .rounded(px(RESOURCE_CONTROL_RADIUS))
            .border_1()
            .map(|this| {
                if warning {
                    this.border_color(color.opacity(0.30))
                        .bg(color.opacity(0.10))
                } else {
                    this.border_color(chrome_ink().opacity(0.12))
                }
            })
            .text_size(px(12.0))
            .line_height(px(NOTICE_LINE))
            .children(rows)
            .children(ignored_rows)
            .when_some(banner.fine, |this, fine| {
                this.child(div().text_color(chrome_ink().opacity(0.70)).child(fine))
            })
            .into_any_element()
    }

    /// Asks the main window to fit the popup to `height` once it changes, and shows the popup
    /// once it has its first measured size.
    ///
    /// CDXC:AgentProviders 2026-11-11 DECISION:
    /// User: opening a usage popup is "also jerky. wish it would fade in smoother please and not adjust size after appearing". The popup opens drawn transparent, without glass, at its estimated size; once its content is laid out and the window moved to the measured size, it fades in on the next frame, so it is never seen at one size and then another.
    fn fit(&mut self, height: f32, window: &mut Window, cx: &mut gpui::Context<Self>) {
        let id = self.id;
        let _ = self.main_app.update(cx, |app, cx| {
            app.fit_account_usage_popup(id, height, cx);
        });
        if self.revealed || self.reveal.is_some() {
            return;
        }
        // Runs after the window move the fit queued, then shows on the frame drawn at that size.
        // The popup is found by the app's own handle to it, never by a window this callback was
        // handed: the user's trace showed the main window faded instead (CDXC:AgentProviders
        // 2026-11-11 in GpuiAppToastWindowChrome.m).
        let _ = window;
        self.reveal = Some(cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |panel, cx| {
                panel.revealed = true;
                cx.notify();
                let id = panel.id;
                let _ = panel.main_app.update(cx, |app, cx| {
                    app.reveal_account_usage_popup(id, cx);
                });
            });
        }));
    }
}

/// The account's badge: its indicator, or its slot number when it has none; "-" hides it.
fn badge(account: &Value) -> Option<String> {
    let indicator = match text(account, "indicator") {
        "" => text(account, "selector"),
        value => value,
    };
    (!indicator.is_empty() && indicator != "-").then(|| indicator.to_string())
}

/// "THIS ACCOUNT", then " · " and the account's (masked) name unless its badge already shows it.
fn account_section_title(account: &Value) -> String {
    match (text(account, "displayName"), badge(account)) {
        ("", _) => "THIS ACCOUNT".to_string(),
        (name, Some(badge)) if badge == name => "THIS ACCOUNT".to_string(),
        (name, _) => format!("THIS ACCOUNT \u{b7} {name}"),
    }
}

/// Notifications' READ / UNREAD heading, with an optional right-hand part.
pub(super) fn section_label(title: impl Into<SharedString>) -> gpui::Div {
    h_flex()
        .w_full()
        .h(px(SECTION_LABEL_HEIGHT))
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .px(px(2.0))
        .pt(px(4.0))
        .pb(px(7.0))
        .text_size(px(11.0))
        .font_weight(FontWeight::BOLD)
        .text_color(chrome_ink().opacity(0.62))
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title.into()),
        )
}

pub(super) const SECTION_LABEL_HEIGHT: f32 = 24.0;
/// The Notifications body's padding.
const BODY_PADDING: f32 = 10.0;
const BODY_PADDING_TOP: f32 = 8.0;
/// Between the account section and the history section, like UNREAD and READ.
pub(super) const SECTION_GAP: f32 = 10.0;

impl Render for AccountUsagePanel {
    /// CDXC:AgentProviders 2026-09-12 DECISION:
    /// User wants text in the usage dropdowns to be non-selectable.
    fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // The theme and window glass can change while the panel is open.
        self.palette = Palette::new(self.palette.provider);
        self.viewport =
            window.viewport_size().height.as_f32() - TITLEBAR_POPUP_READING_HEADER_HEIGHT - 2.0;
        // While the resets list folds, its clock sets the window's height each frame. A closed
        // list has no height on screen, so its next open measures from nothing.
        if !self.resets_fold.present() {
            self.fold_shown.set(0.0);
        }
        let folding = self.resets_fold.animating();
        if folding {
            let base = self.body_height.get() - self.fold_shown.get();
            let target = TITLEBAR_POPUP_READING_HEADER_HEIGHT
                + 2.0
                + base
                + self.fold_natural.get() * self.resets_fold.fraction();
            if (self.reported_height.get() - target).abs() > 0.5 {
                self.reported_height.set(target);
                let id = self.id;
                let _ = self.main_app.update(cx, |app, cx| {
                    app.fit_account_usage_popup(id, target, cx);
                });
            }
            window.request_animation_frame();
        }
        let notice = shown_notice(&self.account, self.now).map(|notice| self.render_notice(notice));
        let sign_in =
            sign_in_banner(&self.account).map(|banner| self.render_sign_in_banner(banner));
        let panel = cx.entity().downgrade();
        let reported = self.reported_height.clone();
        let body_height = self.body_height.clone();
        let scroll = self.scroll.clone();
        let body = v_flex()
            .relative()
            .w_full()
            .p(px(BODY_PADDING))
            .pt(px(BODY_PADDING_TOP))
            .children(sign_in)
            .child(self.render_account_label(cx))
            .child(self.render_limits(cx))
            .children(notice)
            .when(
                !self.palette.provider.usage_only() && self.account["hub"] != true,
                |body| body.child(self.render_history(cx)),
            )
            // CDXC:AgentProviders 2026-10-30 DECISION:
            // User: the panel's height fits its content, up to what fits on screen, then it
            // scrolls: no empty gap under Codex, no cut-off buttons on Claude. The body reports
            // its laid-out height and the main window re-places the popup above the tile.
            .child(
                gpui::canvas(
                    move |bounds, window, cx| {
                        body_height.set(bounds.size.height.as_f32());
                        // The fold's clock drives the window while it moves.
                        if folding {
                            return;
                        }
                        // CDXC:AgentProviders 2026-12-13 WHY:
                        // User: the popup stopped short of the room the window had and scrolled,
                        // cutting off the history chart. The body's own bounds could read the
                        // scroll area's height instead of the content's, so the popup stayed at its
                        // first estimate; the scroll area's overflow tells the content's real height.
                        let viewport = scroll.bounds().size.height.as_f32();
                        let overflow = scroll.max_offset().y.as_f32().max(0.0);
                        // Only while it overflows: otherwise the body's own height, so the popup
                        // can also shrink (collapsing a list, an empty history).
                        let content = if overflow > 0.5 {
                            bounds.size.height.as_f32().max(viewport + overflow)
                        } else {
                            bounds.size.height.as_f32()
                        };
                        let height = TITLEBAR_POPUP_READING_HEADER_HEIGHT + content + 2.0;
                        // CDXC:AgentProviders 2026-12-13 WHY:
                        // Expanding "More model limits" or history loading left the popup at its
                        // old size: a resize request could be lost while the measured height stayed
                        // "reported", so nothing asked again. The popup's real height is compared
                        // too; fitting to an unchanged frame is a no-op, so a popup capped by the
                        // window settles instead of looping.
                        let actual = window.viewport_size().height.as_f32();
                        if (reported.get() - height).abs() > 0.5 || (actual - height).abs() > 0.5 {
                            reported.set(height);
                            let panel = panel.clone();
                            window.defer(cx, move |window, cx| {
                                let _ = panel.update(cx, |panel, cx| panel.fit(height, window, cx));
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        crate::app::window::popup_frame::popup_open_frame_held(
            resource_panel_frame(),
            v_flex()
                .id("account-usage-panel")
                .size_full()
                .overflow_hidden()
                .font_family(if cfg!(target_os = "macos") {
                    ".AppleSystemUIFont"
                } else {
                    "Segoe UI"
                })
                .font_weight(FontWeight::NORMAL)
                .font_smoothing(false)
                .text_size(px(12.0))
                .line_height(px(17.4))
                .track_focus(&self.focus)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                    if event.keystroke.key == "tab" {
                        if event.keystroke.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                        cx.stop_propagation();
                    } else {
                        let page = window.viewport_size().height * 0.875;
                        let mut offset = this.scroll.offset();
                        match event.keystroke.key.as_str() {
                            "up" => offset.y += px(40.0),
                            "down" => offset.y -= px(40.0),
                            "pageup" => offset.y += page,
                            "pagedown" | "space" => {
                                offset.y -= if event.keystroke.modifiers.shift {
                                    -page
                                } else {
                                    page
                                }
                            }
                            "home" => offset.y = px(0.0),
                            "end" => offset.y = -this.scroll.max_offset().y,
                            _ => return,
                        }
                        offset.y = offset.y.clamp(-this.scroll.max_offset().y, px(0.0));
                        this.scroll.set_offset(offset);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.resets_open && this.confirming.is_none() && this.claiming.is_none() {
                        this.set_resets_open(false, cx);
                    }
                }))
                .child(self.render_header())
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_h_0()
                        .flex_1()
                        .child(
                            div()
                                .id("account-usage-scroll")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .child(body),
                        )
                        .child(
                            Scrollbar::vertical(&self.scroll)
                                .thickness(px(TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH)),
                        ),
                ),
            !self.revealed,
            false,
            cx.reduce_motion(),
        )
    }
}

/// What the amber line under the account's card says, and its button.
#[derive(Debug, PartialEq)]
pub(super) struct AccountNotice {
    message: String,
    button: Option<NoticeButton>,
}

#[derive(Debug, PartialEq)]
struct NoticeButton {
    label: String,
    /// The saved account to start signing in, else the button only opens Settings > Accounts.
    reconnect: Option<String>,
}

/// CDXC:AgentProviders 2026-10-31 DECISION:
/// User: "this error is not clear at all. what is a helper? why isn't there a button i can click on to relogin for that account or to go to the accounts settings page". The notice is the core's account problem, the words and action the chat's Accounts & limits panel shows (`account_problem`). An account on another computer can't be signed in from this one's Settings, so its notice says where to do it and has no button.
fn account_notice(account: &Value, now: i64) -> Option<AccountNotice> {
    if text(account, "status") == "loading" {
        return Some(AccountNotice {
            message: "Loading account usage…".to_string(),
            button: None,
        });
    }
    let problem = ghostex_gx_chat_core::menus::native_accounts::account_problem(account, now)?;
    let remote = !matches!(text(account, "titlebarMachine"), "" | "local");
    if remote && problem.action.is_some() {
        return Some(AccountNotice {
            message: "This account needs signing in on the computer it's saved on.".to_string(),
            button: None,
        });
    }
    let reconnect = problem.action.as_deref() == Some("Reconnect");
    Some(AccountNotice {
        message: crate::app::titlebar::account_usage::account_display_text(&problem.message),
        button: problem.action.map(|label| NoticeButton {
            label,
            reconnect: reconnect.then(|| text(account, "id").to_string()),
        }),
    })
}

/// The banner at the top of the popup while the account is signed out on some computer.
#[derive(Debug, PartialEq)]
pub(super) struct SignInBanner {
    signed_out: Vec<SignedOutRow>,
    /// The computers the user said the account isn't used on (`ignored`), each with its Undo.
    ignored: Vec<SignedOutRow>,
    /// Where the account is fine, and any computer that can't be reached.
    fine: Option<String>,
    /// The card's own copy is one of the signed-out (or not used) ones, so the notice under the
    /// card would only say it again.
    covers_shown: bool,
}

#[derive(Debug, PartialEq)]
struct SignedOutRow {
    /// "Signed out here", "Signed out on Mac Studio", "Not used on m7-arch".
    message: String,
    /// "here", "on Mac Studio": its Don't use button's words.
    place: String,
    /// The account to sign in again, and the remote computer it is on (`None` here).
    account: Option<String>,
    machine: Option<String>,
    /// Unique per row, for the button's element id.
    key: String,
}

/// CDXC:AgentProviders 2026-11-20 DECISION:
/// User, of an amber card whose popup said nothing about it: "I see it's yellow so it's not
/// connected, but when I open it it doesn't say anything about this so I can fix it with 1 click".
/// While the account is signed out on any computer the popup opens with a banner: one line per
/// computer it is signed out on ("Signed out here", "Signed out on Mac Studio") with Sign in
/// again, which opens Settings > Accounts on that account with its sign-in started, on that
/// computer through the page's machine picker for another computer (the chat's Reconnect does the
/// same), then where it is still signed in and any computer that can't be reached. The computers
/// come from `signInComputers` (`usage_popup_account`).
///
/// CDXC:AgentProviders 2026-11-20 DECISION:
/// User: "I want this account to actually not be signed in on arch, but I still see the warning.
/// Can we have a button to dismiss the warning?". Each signed-out line has an x, "Don't use on
/// m7-arch", which tells that computer (`SavedAccount::sign_in_ignored`): its line becomes "Not
/// used on m7-arch · Undo" and the card stops turning amber for it, until the account signs in
/// there again or the user presses Undo. With nothing else to say the banner is a plain line.
fn sign_in_banner(account: &Value) -> Option<SignInBanner> {
    let computers = array(account, "signInComputers");
    let state = |computer: &Value| text(computer, "state").to_string();
    if !computers
        .iter()
        .any(|computer| matches!(state(computer).as_str(), "signedOut" | "ignored"))
    {
        return None;
    }
    let here = |computer: &Value| computer["here"] == true;
    let place = |computer: &&Value| {
        if here(computer) {
            "here".to_string()
        } else {
            format!("on {}", text(computer, "name"))
        }
    };
    let id = text(account, "id");
    let row = |computer: &Value, message: String| SignedOutRow {
        message,
        place: place(&computer),
        account: (!id.is_empty()).then(|| id.to_string()),
        machine: (!here(computer)).then(|| text(computer, "machine").to_string()),
        key: text(computer, "machine").to_string(),
    };
    let signed_out = computers
        .iter()
        .filter(|computer| state(computer) == "signedOut")
        .map(|computer| {
            let words = match here(computer) {
                true => "Signed out here".to_string(),
                false => format!("Signed out on {}", text(computer, "name")),
            };
            row(computer, words)
        })
        .collect();
    let ignored = computers
        .iter()
        .filter(|computer| state(computer) == "ignored")
        .map(|computer| row(computer, format!("Not used {}", place(&computer))))
        .collect();
    let list = |state_name: &str| -> Vec<String> {
        computers
            .iter()
            .filter(|computer| state(computer) == state_name)
            .map(|computer| place(&computer))
            .collect()
    };
    let mut fine = Vec::new();
    let signed_in = list("signedIn");
    if !signed_in.is_empty() {
        fine.push(format!("Signed in {}.", spoken_list(&signed_in)));
    }
    let unreachable = list("unreachable");
    if !unreachable.is_empty() {
        let names: Vec<String> = unreachable
            .iter()
            .map(|place| place.trim_start_matches("on ").to_string())
            .map(|name| {
                if name == "here" {
                    "this computer".into()
                } else {
                    name
                }
            })
            .collect();
        fine.push(format!("Can't reach {} right now.", spoken_list(&names)));
    }
    let fine = (!fine.is_empty()).then(|| fine.join(" "));
    Some(SignInBanner {
        // Where it is fine matters only next to a computer it is signed out on.
        fine: fine.filter(|_| !Vec::is_empty(&signed_out)),
        signed_out,
        ignored,
        covers_shown: computers.iter().any(|computer| {
            computer["shown"] == true && matches!(state(computer).as_str(), "signedOut" | "ignored")
        }),
    })
}

/// The notice under the card, unless the sign-in banner already says the card's copy is signed
/// out and offers its sign-in.
fn shown_notice(account: &Value, now: i64) -> Option<AccountNotice> {
    if sign_in_banner(account).is_some_and(|banner| banner.covers_shown) {
        return None;
    }
    account_notice(account, now)
}

/// The sign-in banner's height with the gap under it, 0 without one.
fn sign_in_banner_height(account: &Value) -> f32 {
    let Some(banner) = sign_in_banner(account) else {
        return 0.0;
    };
    let rows = banner.signed_out.len() as f32;
    let lines = banner.ignored.len() as f32;
    let fine = if banner.fine.is_some() {
        NOTICE_LINE + 5.0
    } else {
        0.0
    };
    NOTICE_GAP
        + 14.0
        + 2.0
        + rows * CONTROL_HEIGHT
        + lines * NOTICE_LINE
        + (rows + lines - 1.0) * 5.0
        + fine
}

/// "a", "a and b", "a, b and c".
fn spoken_list(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

const NOTICE_GAP: f32 = 8.0;
const NOTICE_LINE: f32 = 17.0;

/// The panel's height before it has drawn, from the same rows it draws, so the popup opens at
/// about the right size; the body's measured height then fits it exactly (fine print or a notice
/// that wraps, an open reset list).
pub(crate) fn estimated_height(account: &Value) -> f32 {
    use super::history::*;
    use super::limits::*;
    let account = popup_account(account);
    let codex = text(&account, "provider") == "codex";
    let provider = super::provider::UsageProvider::of(&account);
    let windows = array(&account, "usage");
    let scoped = windows.iter().any(|w| !text(w, "model").is_empty());
    let bars = 2 + usize::from(!codex && scoped);
    let shown_others = windows
        .iter()
        .filter(|w| w["id"] != "spend")
        .count()
        .saturating_sub(bars);
    let card_chrome = CARD_PADDING_Y * 2.0 + 2.0;
    if provider.usage_only() {
        // One row per window, then the plan and details rows; no history section.
        let bars = windows.len().max(1) as f32;
        let rows =
            usize::from(!text(&account, "plan").is_empty()) + array(&account, "details").len();
        let mut limits =
            bars * (LIMIT_LINE + LIMIT_BAR_GAP + LIMIT_BAR_HEIGHT) + (bars - 1.0) * LIMIT_GAP;
        if rows > 0 {
            limits += 1.0 + SEPARATOR_MARGIN * 2.0 + rows as f32 * KV_ROW_HEIGHT;
        }
        let notice = shown_notice(&account, now()).is_some();
        return TITLEBAR_POPUP_READING_HEADER_HEIGHT
            + 2.0
            + sign_in_banner_height(&account)
            + BODY_PADDING_TOP
            + BODY_PADDING
            + SECTION_LABEL_HEIGHT
            + card_chrome
            + limits
            + if notice {
                NOTICE_GAP + 14.0 + 2.0 + NOTICE_LINE
            } else {
                0.0
            };
    }
    let mut limits = bars as f32 * (LIMIT_LINE + LIMIT_BAR_GAP + LIMIT_BAR_HEIGHT)
        + (bars - 1) as f32 * LIMIT_GAP;
    if shown_others > 0 {
        limits += LIMIT_GAP + 22.0;
    }
    let resets = codex
        || account["resetCredits"].is_u64()
        || !text(&account, "resetCreditsError").is_empty();
    let rows = usize::from(!codex) + usize::from(resets);
    if rows > 0 {
        limits += 1.0 + SEPARATOR_MARGIN * 2.0 + rows as f32 * KV_ROW_HEIGHT;
    }
    let notice = shown_notice(&account, now()).is_some();
    let history_notice = history_notice(&account);
    let history_card = CHART_HEIGHT
        + 4.0
        + AXIS_LINE
        + STATS_GAP
        + STAT_LABEL_LINE
        + 1.0
        + STAT_VALUE_LINE
        + FINE_PRINT_GAP
        + FINE_PRINT_LINE
        + history_notice.map_or(0.0, history_notice_height);
    TITLEBAR_POPUP_READING_HEADER_HEIGHT
        + 2.0
        + sign_in_banner_height(&account)
        + BODY_PADDING_TOP
        + BODY_PADDING
        + SECTION_LABEL_HEIGHT
        + card_chrome
        + limits
        + if notice {
            NOTICE_GAP + 14.0 + 2.0 + NOTICE_LINE
        } else {
            0.0
        }
        + SECTION_GAP
        + SECTION_LABEL_HEIGHT
        + card_chrome
        + history_card
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn claude() -> Value {
        json!({
            "provider": "claude", "indicator": "ST", "name": "ST", "status": "ready",
            "usage": [
                {"id": "fiveHour", "usedPercent": 1, "limitWindowSeconds": 18000},
                {"id": "sevenDay", "usedPercent": 76, "limitWindowSeconds": 604800},
                {"id": "sevenDayFable", "model": "Fable", "usedPercent": 0},
                {"id": "spend", "usedPercent": null},
            ],
            "usageHistory": {"status": "complete", "hasData": true, "days": []},
        })
    }

    fn codex() -> Value {
        json!({
            "provider": "codex", "indicator": "SP", "name": "yahia@shortpoint.com",
            "email": "yahia@shortpoint.com", "status": "ready", "resetCredits": 1,
            "usage": [
                {"id": "fiveHour", "usedPercent": null, "limitWindowSeconds": 18000},
                {"id": "sevenDay", "usedPercent": 0, "limitWindowSeconds": 604800},
            ],
            "usageHistory": {"status": "complete", "hasData": true, "days": []},
        })
    }

    #[test]
    fn the_account_label_adds_the_name_only_when_the_badge_does_not_show_it() {
        let named = json!({"displayName": "ST", "indicator": "ST"});
        assert_eq!(account_section_title(&named), "THIS ACCOUNT");
        let email = json!({"displayName": "y•••a@•••••.•••", "indicator": "SP"});
        assert_eq!(
            account_section_title(&email),
            "THIS ACCOUNT · y•••a@•••••.•••"
        );
        let slot = json!({"displayName": "MS", "selector": "4"});
        assert_eq!(account_section_title(&slot), "THIS ACCOUNT · MS");
        let hidden = json!({"displayName": "", "indicator": "-"});
        assert_eq!(account_section_title(&hidden), "THIS ACCOUNT");
    }

    #[test]
    fn the_fine_print_carries_the_tokens_unit() {
        assert_eq!(
            super::super::history::fine_print("+04:00"),
            "Tokens from conversation logs · Cached tokens included · Days in +04:00"
        );
        assert_eq!(
            super::super::history::fine_print(""),
            "Tokens from conversation logs · Cached tokens included"
        );
    }

    #[test]
    fn the_notice_says_what_to_do_and_offers_the_fix() {
        let account = |status: &str, error: Option<&str>, machine: &str| {
            json!({
                "id": "codex-a6d6", "status": status, "usageError": error,
                "titlebarMachine": machine,
            })
        };
        let missing = "This account isn't signed in on this computer. Reconnect it.";
        let notice = account_notice(&account("unavailable", Some(missing), "local"), 0).unwrap();
        assert_eq!(notice.message, missing);
        assert_eq!(
            notice.button,
            Some(NoticeButton {
                label: "Reconnect".into(),
                reconnect: Some("codex-a6d6".into()),
            })
        );
        // Every sign-in state offers it, with or without words from gxserver.
        for status in ["loginRequired", "identityChanged"] {
            let notice = account_notice(&account(status, None, "local"), 0).unwrap();
            assert_eq!(notice.button.unwrap().label, "Reconnect", "{status}");
        }
        // Turned off: Settings is the fix, and nothing to sign in to.
        let notice = account_notice(&account("disabled", None, "local"), 0).unwrap();
        assert_eq!(
            notice.button,
            Some(NoticeButton {
                label: "Open Settings".into(),
                reconnect: None,
            })
        );
        // Nothing to press: the words say why.
        let retrying = "Usage could not be read yet. Ghostex keeps trying.";
        let notice = account_notice(&account("ready", Some(retrying), "local"), 0).unwrap();
        assert_eq!((notice.message.as_str(), notice.button), (retrying, None));
        // Another computer's account can't be signed in from here.
        let notice = account_notice(&account("unavailable", Some(missing), "remote-1"), 0).unwrap();
        assert_eq!(notice.button, None);
        assert!(notice.message.contains("the computer it's saved on"));
        // Loading says so, and a healthy account has no notice.
        let notice = account_notice(&account("loading", None, "local"), 0).unwrap();
        assert_eq!(notice.button, None);
        assert_eq!(account_notice(&account("ready", None, "local"), 0), None);
    }

    #[test]
    fn the_popup_says_where_the_account_is_signed_out_and_offers_the_sign_in_there() {
        let computer = |machine: &str, name: &str, state: &str, shown: bool| json!({"machine": machine, "name": name, "here": machine == "local", "shown": shown, "state": state});
        let account = |computers: Vec<Value>| {
            json!({
                "id": "claude-sp", "status": "ready", "titlebarMachine": "local",
                "signInComputers": computers,
            })
        };
        // Signed out on another computer only: its row signs in there, and here is fine.
        let elsewhere = account(vec![
            computer("local", "MacBook", "signedIn", true),
            computer("remote-1", "Mac Studio", "signedOut", false),
        ]);
        let banner = sign_in_banner(&elsewhere).unwrap();
        assert_eq!(
            banner.signed_out,
            vec![SignedOutRow {
                message: "Signed out on Mac Studio".into(),
                place: "on Mac Studio".into(),
                account: Some("claude-sp".into()),
                machine: Some("remote-1".into()),
                key: "remote-1".into(),
            }]
        );
        assert_eq!(banner.fine.as_deref(), Some("Signed in here."));
        assert!(!banner.covers_shown);
        // Signed out here: the banner replaces the notice under the card.
        let mut here = account(vec![
            computer("local", "MacBook", "signedOut", true),
            computer("remote-1", "Mac Studio", "signedIn", false),
            computer("remote-2", "Work PC", "unreachable", false),
        ]);
        here["status"] = json!("loginRequired");
        let banner = sign_in_banner(&here).unwrap();
        assert_eq!(banner.signed_out[0].message, "Signed out here");
        assert_eq!(banner.signed_out[0].machine, None);
        assert_eq!(
            banner.fine.as_deref(),
            Some("Signed in on Mac Studio. Can't reach Work PC right now.")
        );
        assert!(banner.covers_shown);
        assert_eq!(shown_notice(&here, 0), None);
        assert!(account_notice(&here, 0).is_some());
        assert!(estimated_height(&here) > estimated_height(&elsewhere) - 1.0);
        // Signed in everywhere: no banner.
        let fine = account(vec![
            computer("local", "MacBook", "signedIn", true),
            computer("remote-1", "Mac Studio", "unreachable", false),
        ]);
        assert_eq!(sign_in_banner(&fine), None);
        assert_eq!(
            spoken_list(&["a".into(), "b".into(), "c".into()]),
            "a, b and c"
        );
    }

    /// Codex has two limits and no Extra usage row, so it opens shorter than Claude instead of
    /// both taking a fixed 640px; a notice or a history warning adds its line.
    #[test]
    fn the_opening_height_follows_the_rows_the_panel_draws() {
        let claude_height = estimated_height(&claude());
        let codex_height = estimated_height(&codex());
        assert!(
            codex_height < claude_height,
            "{codex_height} < {claude_height}"
        );
        assert!(claude_height < 640.0, "{claude_height}");
        // Claude: one more limit (Fable) and the Extra usage row; Codex has its resets row.
        let limit = super::super::limits::LIMIT_LINE
            + super::super::limits::LIMIT_BAR_GAP
            + super::super::limits::LIMIT_BAR_HEIGHT
            + super::super::limits::LIMIT_GAP;
        assert_eq!(claude_height - codex_height, limit);
        let mut failing = codex();
        failing["usageError"] = json!("Could not read usage.");
        assert!(estimated_height(&failing) > codex_height);
        let mut loading = codex();
        loading["usageHistory"] = json!({"status": "loading"});
        assert!(estimated_height(&loading) > codex_height);
    }
}
