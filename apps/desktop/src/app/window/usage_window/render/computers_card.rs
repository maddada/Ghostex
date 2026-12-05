//! Usage's Computers card at the top of Cost and Tokens, with its spinner, state icons and row
//! buttons (moved out of render.rs unchanged).

use super::*;

impl UsageWindowRoot {
    /// The Computers card at the top of Cost and Tokens: the one place each chosen computer's state
    /// shows (a spinner while it is read, its figure once counted, Update or Try again when it can't
    /// be counted), under a first line that sums them up. It folds once all are counted.
    ///
    /// CDXC:AgentProviders 2026-12-05 DECISION:
    /// User picked option C of the Usage loading mockups ("Computers card at the top"): the
    /// Computers list moves to the top and replaces the notes above the figures; its first line says
    /// "Reading <computer>…", "1 of 3 computers counted" or "All 3 computers counted"; grey
    /// placeholders shaped like the figures show until a computer answers; nothing shows twice, so
    /// the computer picker lists no state. Same on the phone (src/usage/CostView.tsx). With no
    /// computer chosen there is nothing to sum up, so there is no card.
    pub(super) fn render_computers_card(
        &self,
        view: &View,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let metric = self.metric;
        let chosen: Vec<&data::Computer> = self
            .computers
            .iter()
            .filter(|c| self.chosen_computers.contains(&c.id))
            .collect();
        if chosen.is_empty() {
            return None;
        }
        let reading: Vec<&data::Computer> = chosen
            .iter()
            .copied()
            .filter(|c| c.phase() == Phase::Reading)
            .collect();
        let counted = chosen
            .iter()
            .filter(|c| c.phase() == Phase::Counted)
            .count();
        let all_counted = counted == chosen.len();
        let open = self.computers_card_open.unwrap_or(!all_counted);
        let (summary_icon, summary) = match (reading.as_slice(), chosen.as_slice()) {
            ([one], _) => (
                spinner("usage-card-reading", 14.0, p.muted),
                format!("Reading {}…", one.name),
            ),
            ([_, _, ..], _) => (
                spinner("usage-card-reading", 14.0, p.muted),
                format!("Reading {} computers…", reading.len()),
            ),
            ([], [one]) if all_counted => (
                state_icon(Phase::Counted, p),
                format!("{} counted", one.name),
            ),
            ([], _) if all_counted => (
                state_icon(Phase::Counted, p),
                format!("All {} computers counted", chosen.len()),
            ),
            ([], _) => (
                state_icon(Phase::Outdated, p),
                format!(
                    "{counted} of {} computer{} counted",
                    chosen.len(),
                    if chosen.len() == 1 { "" } else { "s" }
                ),
            ),
        };
        let now = super::saved::now_ms();
        let rows = chosen.iter().enumerate().map(|(index, computer)| {
            let phase = computer.phase();
            let figure = view
                .computers
                .iter()
                .find(|(id, _)| *id == computer.id)
                .map(|(_, sum)| data::figure(sum.value(metric), metric));
            let partial = matches!(&computer.state, ComputerState::Ready(answer)
                if answer["status"] == "partial");
            let icon = match phase {
                Phase::Reading => spinner(("usage-card-row-spinner", index), 14.0, p.muted),
                other => state_icon(other, p),
            };
            let right: AnyElement = match phase {
                Phase::Counted => label(figure.unwrap_or_default(), 12.5, p.ink)
                    .font_weight(FontWeight::SEMIBOLD)
                    .into_any_element(),
                Phase::Reading => match (&computer.saved, figure) {
                    // Its last saved figure, said to be not the latest.
                    (Some(saved), Some(figure)) => h_flex()
                        .gap(px(6.0))
                        .child(label(data::saved_ago(saved.at_ms, now), 11.0, p.dim))
                        .child(label(figure, 12.5, p.muted))
                        .into_any_element(),
                    _ => label("Reading…", 11.5, p.muted).into_any_element(),
                },
                Phase::Outdated => {
                    let id = computer.id.clone();
                    h_flex()
                        .gap(px(8.0))
                        .child(label("Needs an update", 11.5, p.warm))
                        .when_some(self.update_button(computer), |this, update| {
                            let op = update.op;
                            this.child(
                                button_owned(
                                    ("usage-card-update", index),
                                    update.label,
                                    update.busy,
                                    p,
                                )
                                .when(!update.busy, |this| {
                                    this.on_click(cx.listener(
                                        move |this, _: &ClickEvent, _, cx| {
                                            this.update_computer(&id, op, cx)
                                        },
                                    ))
                                }),
                            )
                        })
                        .into_any_element()
                }
                Phase::Failed => {
                    let id = computer.id.clone();
                    let reason = match &computer.state {
                        ComputerState::Failed(error) => error.trim().to_string(),
                        _ => String::new(),
                    };
                    h_flex()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id(("usage-card-failed", index))
                                .child(label("Didn't answer", 11.5, p.warm))
                                // The raw reason stays behind a hover, as details.
                                .tooltip(move |window, cx| {
                                    Tooltip::new(reason.clone()).build(window, cx)
                                }),
                        )
                        .child(
                            button_owned(("usage-card-retry", index), "Try again".into(), false, p)
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    this.retry_computer(&id, cx)
                                })),
                        )
                        .into_any_element()
                }
            };
            v_flex()
                .px(px(12.0))
                .py(px(7.0))
                .border_t_1()
                .border_color(p.line)
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .child(div().w(px(14.0)).flex_shrink_0().child(icon))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(12.5))
                                .text_color(p.ink)
                                .child(computer.name.clone()),
                        )
                        .child(right),
                )
                .when(partial, |this| {
                    this.child(
                        div()
                            .pl(px(22.0))
                            .text_size(px(11.0))
                            .text_color(p.muted)
                            .child("Some records couldn't be read. Its figure may be low."),
                    )
                })
                .into_any_element()
        });
        let card = card(p)
            .w_full()
            .overflow_hidden()
            .child(
                h_flex()
                    .id("usage-computers-card-head")
                    .gap(px(8.0))
                    .px(px(12.0))
                    .py(px(8.0))
                    .cursor_pointer()
                    .hover(move |this| this.bg(p.raised))
                    .child(div().w(px(14.0)).flex_shrink_0().child(summary_icon))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.ink)
                            .child(summary),
                    )
                    .child(titlebar_svg_icon(
                        if open {
                            "titlebar/chevron-up.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        },
                        12.0,
                        p.muted,
                    ))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.toggle_computers_card(open, cx)
                    })),
            )
            .when(open, |this| this.children(rows))
            .into_any_element();
        Some(card)
    }
}

/// The turning loader a computer that is being read shows.
fn spinner(id: impl Into<gpui::ElementId>, size: f32, color: Hsla) -> AnyElement {
    gpui::svg()
        .path("titlebar/loader2.svg")
        .flex_shrink_0()
        .size(px(size))
        .text_color(color)
        .with_animation(
            id,
            gpui::Animation::new(std::time::Duration::from_millis(900))
                .repeat()
                .with_max_fps(crate::app::helpers::INDICATOR_MAX_FPS),
            |svg, delta| {
                svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}

/// A counted computer's check, an outdated one's warning, a silent one's cross.
fn state_icon(phase: Phase, p: Ink) -> AnyElement {
    let (icon, color) = match phase {
        Phase::Counted => ("titlebar/check.svg", p.good),
        Phase::Outdated => ("titlebar/alert-circle.svg", p.warm),
        _ => ("titlebar/x.svg", p.muted),
    };
    titlebar_svg_icon(icon, 14.0, color).into_any_element()
}

/// A small row button whose label is worked out at draw time (Update, Check for updates).
fn button_owned(
    id: impl Into<gpui::ElementId>,
    text: String,
    busy: bool,
    p: Ink,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(9.0))
        .py(px(3.0))
        .rounded(px(7.0))
        .text_size(px(12.0))
        .bg(p.raised)
        .border_1()
        .border_color(p.line)
        .text_color(if busy { p.muted } else { p.ink })
        .when(!busy, |this| {
            this.cursor_pointer().hover(move |this| this.bg(p.selected))
        })
        .child(text)
}
