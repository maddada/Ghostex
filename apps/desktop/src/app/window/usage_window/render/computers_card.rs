//! Usage's computer reading status: a line in the top bar while the chosen computers are read or
//! when one could not be counted, with each computer's state in a list that floats under it on
//! hover; and the same list as a card when no computer could be counted at all.

use super::*;

impl UsageWindowRoot {
    /// The top bar's reading status, after the dates: "Reading <computer>…" or "Reading 3
    /// computers…" with a spinner while any chosen computer is read, then "1 computer not read"
    /// while one can't be counted, and nothing once every one is counted. Hovering it floats each
    /// computer's state under it (a spinner, its figure, Update or Try again).
    ///
    /// CDXC:AgentProviders 2026-12-05 DECISION:
    /// User, of the Cost view's left column running far below the chart: "i hate seeing this empty area here pls fix ... also please move the area where we show the machines that are being read to not affect the height of the chart". On the Live page they picked the top bar after the dates (U1), "make hovering on it show the stats (shouln't push rest of elements)": the status line keeps one spot in the bar, and the per-computer list floats over the page instead of taking room in it. Supersedes the Computers card at the top of the left column (option C of the Usage loading mockups, earlier the same day); the rest of that decision stands: its first line's wording, grey placeholders shaped like the figures until a computer answers, and each computer's state shown once, so the computer picker lists no state. With no computer counted and none being read there is no chart to keep level with, so the list shows as a card in the left column instead (`render_computers_list`). The phone's Cost view (src/usage/CostView.tsx) stacks everything in one column and keeps its card.
    pub(super) fn render_reading_status(
        &self,
        view: &View,
        p: Ink,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let chosen = self.chosen_computer_list();
        let reading: Vec<&data::Computer> = chosen
            .iter()
            .copied()
            .filter(|c| c.phase() == Phase::Reading)
            .collect();
        let not_counted = chosen
            .iter()
            .filter(|c| c.phase() != Phase::Counted)
            .count();
        if not_counted == 0 || self.computers_list_inline() {
            return None;
        }
        let (icon, summary) = match reading.as_slice() {
            [one] => (
                spinner("usage-status-reading", 13.0, p.muted),
                format!("Reading {}…", one.name),
            ),
            [_, _, ..] => (
                spinner("usage-status-reading", 13.0, p.muted),
                format!("Reading {} computers…", reading.len()),
            ),
            [] => (
                titlebar_svg_icon("titlebar/alert-circle.svg", 13.0, p.muted).into_any_element(),
                format!(
                    "{not_counted} computer{} not read",
                    if not_counted == 1 { "" } else { "s" }
                ),
            ),
        };
        let open = self.reading_status_hovered || self.reading_list_hovered;
        let list = open.then(|| {
            let fill: Hsla = chrome_color(0x1b1c1f, 0xffffff).into();
            let backdrop = floating_glass_active(window)
                .then(|| {
                    floating_glass_backdrop(
                        gpui::Corners::all(px(CARD_RADIUS)),
                        fill,
                        chrome_uses_light_appearance(),
                    )
                })
                .flatten();
            let panel = v_flex()
                .relative()
                .w(px(330.0))
                .rounded(px(CARD_RADIUS))
                .border_1()
                .border_color(p.line)
                .overflow_hidden()
                .shadow_lg()
                .bg(if backdrop.is_some() {
                    gpui::transparent_black()
                } else {
                    fill
                })
                .children(backdrop)
                .children(self.computer_rows(&chosen, view, p, cx));
            // Drawn over the page, so the bar and the figures under it never move; its top padding
            // bridges the gap from the status line, so the pointer never leaves both on the way.
            deferred(
                div()
                    .id("usage-reading-list")
                    .absolute()
                    .top(relative(1.0))
                    .left_0()
                    .pt(px(4.0))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if this.reading_list_hovered != *hovered {
                            this.reading_list_hovered = *hovered;
                            cx.notify();
                        }
                    }))
                    .child(panel),
            )
            .with_priority(3)
        });
        Some(
            div()
                .relative()
                .flex_shrink_0()
                .child(
                    h_flex()
                        .id("usage-reading-status")
                        .gap(px(6.0))
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(7.0))
                        .when(open, |this| this.bg(p.raised))
                        .child(icon)
                        .child(label(summary, 12.0, p.muted).whitespace_nowrap())
                        .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                            if this.reading_status_hovered != *hovered {
                                this.reading_status_hovered = *hovered;
                                cx.notify();
                            }
                        })),
                )
                .children(list)
                .into_any_element(),
        )
    }

    /// Each chosen computer's state as a card in the left column, for when no chosen computer could
    /// be counted and none is being read: then there is nothing else to show, and nothing beside it
    /// to keep level with.
    pub(super) fn render_computers_list(
        &self,
        view: &View,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.computers_list_inline() {
            return None;
        }
        let chosen = self.chosen_computer_list();
        let summary = format!(
            "0 of {} computer{} counted",
            chosen.len(),
            if chosen.len() == 1 { "" } else { "s" }
        );
        Some(
            card(p)
                .w_full()
                .overflow_hidden()
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .px(px(12.0))
                        .py(px(8.0))
                        .border_b_1()
                        .border_color(p.line)
                        .child(
                            div()
                                .w(px(14.0))
                                .flex_shrink_0()
                                .child(state_icon(Phase::Outdated, p)),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.ink)
                                .child(summary),
                        ),
                )
                .children(self.computer_rows(&chosen, view, p, cx))
                .into_any_element(),
        )
    }

    fn chosen_computer_list(&self) -> Vec<&data::Computer> {
        self.computers
            .iter()
            .filter(|c| self.chosen_computers.contains(&c.id))
            .collect()
    }

    /// No chosen computer counted (no figures, not even saved ones) and none being read.
    fn computers_list_inline(&self) -> bool {
        let chosen = self.chosen_computer_list();
        !chosen.is_empty()
            && chosen
                .iter()
                .all(|c| c.figures().is_none() && c.phase() != Phase::Reading)
    }

    /// One row per computer: its state icon, its name, and its figure, "Reading…", or the Update
    /// or Try again it needs.
    fn computer_rows(
        &self,
        chosen: &[&data::Computer],
        view: &View,
        p: Ink,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let metric = self.metric;
        let now = super::saved::now_ms();
        chosen
            .iter()
            .enumerate()
            .map(|(index, computer)| {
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
                                    .when(
                                        !update.busy,
                                        |this| {
                                            this.on_click(cx.listener(
                                                move |this, _: &ClickEvent, _, cx| {
                                                    this.update_computer(&id, op, cx)
                                                },
                                            ))
                                        },
                                    ),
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
                                        crate::app::screenshot_mode::tooltip(reason.clone())
                                            .build(window, cx)
                                    }),
                            )
                            .child(
                                button_owned(
                                    ("usage-card-retry", index),
                                    "Try again".into(),
                                    false,
                                    p,
                                )
                                .on_click(cx.listener(
                                    move |this, _: &ClickEvent, _, cx| this.retry_computer(&id, cx),
                                )),
                            )
                            .into_any_element()
                    }
                };
                v_flex()
                    .px(px(12.0))
                    .py(px(7.0))
                    .when(index > 0, |this| this.border_t_1().border_color(p.line))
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
            })
            .collect()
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
