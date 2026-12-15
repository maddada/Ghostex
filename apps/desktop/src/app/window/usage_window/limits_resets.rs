//! A Limits card's footer: "N limit resets left" and, behind a chevron alone, the account's resets
//! (when each expires, each with its own Use). Use asks "Use this reset now?" in place with what
//! the reset clears and how many are left after it (the chat core's `LimitReset::confirm`), and
//! Reset claims it on the computer that owns the account, as the account pop-up's list does
//! (`redeem_account_reset_then`). The user's pick is Q688 in gx-chat-core `menus/limits_cards.rs`.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use ghostex_gx_chat_core::menus::limits_cards::{LimitReset, LimitsCard};
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div,
    prelude::FluentBuilder as _, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::Value;

use super::UsageWindowRoot;
use super::render::{Ink, label, text};
use crate::app::helpers::titlebar_svg_icon;

/// A reset on one card: (the account's `titlebarKey`, the reset's `key`).
type ResetRef = (String, String);

/// Which reset lists are open, the reset asking "Use this reset now?", the one being claimed, and
/// what came of each card's last claim.
#[derive(Default)]
pub(crate) struct ResetState {
    open: BTreeSet<String>,
    confirming: Option<ResetRef>,
    claiming: Option<ResetRef>,
    /// One idempotency key per reset, kept for its retries, so a retried claim never spends a
    /// second reset (as the account pop-up does).
    request_ids: HashMap<ResetRef, String>,
    /// Resets claimed here, hidden until the account's next reading drops them.
    claimed: BTreeSet<ResetRef>,
    /// Each card's last claim: (outcome, sentence).
    result: BTreeMap<String, (String, String)>,
}

impl ResetState {
    /// A card's list open and one of its resets asking "Use this reset now?", as two clicks
    /// leave it: the native-modal-demo's `limits-confirm` state.
    #[allow(dead_code)]
    pub(crate) fn asking(card: String, reset: String) -> Self {
        Self {
            open: BTreeSet::from([card.clone()]),
            confirming: Some((card, reset)),
            ..Self::default()
        }
    }
}

impl UsageWindowRoot {
    /// The card's footer, when the account reports a count of resets.
    pub(super) fn resets_footer(
        &self,
        account: &Value,
        limits: &LimitsCard,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let count = limits.resets_left?;
        let key = text(account, "titlebarKey").to_string();
        let resets: Vec<&LimitReset> = limits
            .resets
            .iter()
            .filter(|reset| {
                !self
                    .resets
                    .claimed
                    .contains(&(key.clone(), reset.key.clone()))
            })
            .collect();
        let open = !resets.is_empty() && self.resets.open.contains(&key);
        let ready = account["status"] == "ready";
        let head =
            h_flex()
                .id(SharedString::from(format!("usage-limit-resets-{key}")))
                .w_full()
                .items_center()
                .gap(px(8.0))
                .child(label(resets_left(count), 12.0, p.dim))
                .child(div().flex_1())
                .when(!resets.is_empty(), |this| {
                    let key = key.clone();
                    this.cursor_pointer()
                        .child(titlebar_svg_icon(
                            if open {
                                "titlebar/chevron-up.svg"
                            } else {
                                "titlebar/chevron-down.svg"
                            },
                            13.0,
                            p.muted,
                        ))
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_resets(&key, cx)
                        }))
                });
        let result = self.resets.result.get(&key).cloned();
        Some(
            v_flex()
                .mt(px(10.0))
                .pt(px(8.0))
                .border_t_1()
                .border_color(p.line)
                .child(head)
                .when(open, |this| {
                    this.child(v_flex().mt(px(8.0)).gap(px(6.0)).children(
                        resets.iter().enumerate().map(|(index, reset)| {
                            self.reset_item(&key, index, reset, ready, p, cx)
                        }),
                    ))
                })
                .when_some(result, |this, (outcome, message)| {
                    this.child(
                        label(
                            message,
                            11.5,
                            if outcome == "success" { p.ink } else { p.muted },
                        )
                        .mt(px(8.0)),
                    )
                })
                .into_any_element(),
        )
    }

    /// One reset: its number, when it expires, and Use; the confirmation under it while it asks,
    /// and "Resetting your usage…" while it is claimed.
    fn reset_item(
        &self,
        key: &str,
        index: usize,
        reset: &LimitReset,
        ready: bool,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let this_reset = (key.to_string(), reset.key.clone());
        let confirming = self.resets.confirming.as_ref() == Some(&this_reset);
        let claiming = self.resets.claiming.as_ref() == Some(&this_reset);
        let busy = self.resets.confirming.is_some() || self.resets.claiming.is_some();
        let row = h_flex()
            .w_full()
            .items_center()
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(7.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(p.line)
            .bg(p.raised)
            .child(
                h_flex()
                    .size(px(20.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .border_1()
                    .border_color(p.line)
                    .text_size(px(11.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.ink)
                    .child((index + 1).to_string()),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .child(
                        label(
                            scoped(
                                reset.scope.as_deref(),
                                reset.expires_in.as_ref().map_or_else(
                                    || "No expiry reported".to_string(),
                                    |expires_in| format!("Expires in {expires_in}"),
                                ),
                            ),
                            12.5,
                            p.ink,
                        )
                        .font_weight(FontWeight::MEDIUM)
                        .truncate(),
                    )
                    .when_some(
                        reset.expires_at.as_deref().and_then(local_date),
                        |this, date| this.child(label(date, 11.0, p.muted)),
                    )
                    .when_some(reset.note.clone(), |this, note| {
                        this.child(label(note, 11.0, p.dim))
                    }),
            )
            .when(claiming, |this| {
                this.child(label("Resetting your usage…", 11.5, p.muted).flex_shrink_0())
            })
            .when(!confirming && !claiming && ready, |this| {
                let id = SharedString::from(format!("usage-limit-reset-use-{key}-{}", reset.key));
                this.child(
                    small_button(id, "Use", p)
                        .when(busy, |this| this.opacity(0.45))
                        .when(!busy, |this| {
                            let this_reset = this_reset.clone();
                            this.cursor_pointer()
                                .hover(move |this| this.bg(p.line))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.confirm_reset(this_reset.clone(), cx)
                                }))
                        }),
                )
            });
        if !confirming {
            return row.into_any_element();
        }
        let id = reset.id.clone();
        v_flex()
            .gap(px(6.0))
            .child(row)
            .child(
                v_flex()
                    .w_full()
                    .gap(px(4.0))
                    .px(px(12.0))
                    .py(px(10.0))
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(p.line)
                    .bg(p.raised)
                    .child(
                        label(
                            match reset.scope.as_deref() {
                                Some(scope) => format!("Use this {scope} reset now?"),
                                None => "Use this reset now?".to_string(),
                            },
                            12.5,
                            p.ink,
                        )
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .child(label(reset.confirm.clone(), 11.5, p.muted).line_height(px(16.0)))
                    .child(
                        h_flex()
                            .mt(px(6.0))
                            .gap(px(8.0))
                            .child(
                                small_button("usage-limit-reset-confirm", "Reset", p)
                                    .flex_1()
                                    .justify_center()
                                    .py(px(5.0))
                                    .bg(p.line)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .hover(move |this| this.opacity(0.85))
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        this.claim_reset(id.clone(), cx)
                                    })),
                            )
                            .child(
                                small_button("usage-limit-reset-cancel", "Cancel", p)
                                    .flex_1()
                                    .justify_center()
                                    .py(px(5.0))
                                    .bg(gpui::transparent_black())
                                    .cursor_pointer()
                                    .hover(move |this| this.bg(p.raised))
                                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                        this.cancel_reset(cx)
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    fn toggle_resets(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.resets.open.remove(key) {
            self.resets.open.insert(key.to_string());
        } else if self
            .resets
            .confirming
            .as_ref()
            .is_some_and(|(card, _)| card == key)
        {
            self.resets.confirming = None;
        }
        cx.notify();
    }

    fn confirm_reset(&mut self, reset: ResetRef, cx: &mut Context<Self>) {
        if self.resets.claiming.is_some() {
            return;
        }
        self.resets
            .request_ids
            .entry(reset.clone())
            .or_insert_with(|| uuid::Uuid::new_v4().to_string());
        self.resets.result.remove(&reset.0);
        self.resets.confirming = Some(reset);
        cx.notify();
    }

    fn cancel_reset(&mut self, cx: &mut Context<Self>) {
        self.resets.confirming = None;
        cx.notify();
    }

    fn claim_reset(&mut self, credit_id: String, cx: &mut Context<Self>) {
        let Some(reset) = self.resets.confirming.take() else {
            return;
        };
        let Some(request_id) = self.resets.request_ids.get(&reset).cloned() else {
            cx.notify();
            return;
        };
        let titlebar_key = reset.0.clone();
        self.resets.claiming = Some(reset);
        cx.notify();
        self.redeem_limit_reset(titlebar_key, credit_id, request_id, cx);
    }

    /// The claim's outcome: a used reset (or one the provider says is gone) leaves the list, and
    /// the sentence shows under the card's footer.
    pub(crate) fn finish_reset(&mut self, outcome: &str, message: String, cx: &mut Context<Self>) {
        let Some(reset) = self.resets.claiming.take() else {
            return;
        };
        if matches!(outcome, "success" | "noCredit") {
            self.resets.request_ids.remove(&reset);
            self.resets.claimed.insert(reset.clone());
        }
        let message = if message.is_empty() {
            "Couldn't use the reset. Please try again.".to_string()
        } else {
            message
        };
        self.resets
            .result
            .insert(reset.0, (outcome.to_string(), message));
        cx.notify();
    }
}

/// The card's footer words, as the phone writes them.
pub(super) fn resets_left(count: u64) -> String {
    match count {
        0 => "No limit resets left".to_string(),
        1 => "1 limit reset left".to_string(),
        count => format!("{count} limit resets left"),
    }
}

/// "Tue, Dec 8, 9:00 PM" in this computer's time zone.
fn local_date(at: &str) -> Option<String> {
    chrono::DateTime::parse_from_rfc3339(at).ok().map(|date| {
        date.with_timezone(&chrono::Local)
            .format("%a, %b %-d, %-I:%M %p")
            .to_string()
    })
}

/// A small neutral button, the shape of the card's Try again.
fn small_button(
    id: impl Into<gpui::ElementId>,
    words: &'static str,
    p: Ink,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .flex_shrink_0()
        .px(px(10.0))
        .py(px(3.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(p.line)
        .bg(p.raised)
        .text_size(px(12.0))
        .text_color(p.ink)
        .child(words)
}

/// "Fable · Expires in 2d 4h" for a reset that only covers Fable; an all-usage reset shows no
/// label (CDXC:AgentProviders 2026-12-15 in server/src/accounts/claude_resets.rs `scope`).
fn scoped(scope: Option<&str>, words: String) -> String {
    match scope {
        Some(scope) => format!("{scope} · {words}"),
        None => words,
    }
}
