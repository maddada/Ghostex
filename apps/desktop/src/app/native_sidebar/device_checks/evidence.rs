//! One connection's evidence under Connection details: a sentence, then its checks on demand.
use super::*;

/// How one step of a connection check went.
#[derive(Clone, Copy)]
enum Step {
    Passed,
    Failed,
    NotRun,
}

fn proof_step(v: &Value) -> (Step, &'static str) {
    if v == true {
        (Step::Passed, "Verified")
    } else if v == false {
        (Step::Failed, "Failed")
    } else {
        (Step::NotRun, "Not run")
    }
}

fn reach_step(r: &Value) -> (Step, &str) {
    match route_result(r) {
        v @ ("Reached" | "Ghostex answered") => (Step::Passed, v),
        v @ "No response" => (Step::Failed, v),
        "Untested" => (Step::NotRun, "Not run"),
        v => (Step::NotRun, v),
    }
}

/// The sentence a card leads with: what went wrong and what to do, in the report's own words.
fn sentence(r: &Value, stale: bool) -> String {
    if stale {
        return "These results are out of date. Recheck before relying on them.".into();
    }
    for key in ["fix", "detail"] {
        if let Some(text) = r[key].as_str().filter(|s| !s.trim().is_empty()) {
            return text.to_owned();
        }
    }
    "Not checked yet.".into()
}

fn step_row(step: Step, title: String, value: &str) -> gpui::Div {
    let ink = titlebar_active_text_color();
    let (glyph, fill) = match step {
        Step::Passed => ("✓", channel_color(true)),
        Step::Failed => ("✕", channel_color(false)),
        Step::NotRun => ("–", ink.opacity(0.28)),
    };
    h_flex()
        .w_full()
        .gap(px(10.))
        .items_center()
        .child(
            div()
                .flex_none()
                .size(px(18.))
                .rounded_full()
                .bg(fill)
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(titlebar_popup_menu_background())
                .child(glyph),
        )
        .child(div().flex_1().min_w_0().child(title))
        .child(muted(value.to_owned()).flex_none())
}

impl GhostexGpuiApp {
    /// CDXC:RemoteMachines 2026-12-15 DECISION: the user picked "One sentence, steps on demand" for a connection's details (Q1638), with "when he expands show the checks like in A": the card leads with the state and one sentence of advice, Copy is an icon in its header, and Show the 4 checks opens the checklist (a tick, cross or dash per step). Replaces the label and value list.
    pub(super) fn link_evidence(
        &self,
        n: usize,
        key: String,
        title: String,
        state: (&str, gpui::Hsla),
        r: &Value,
        stale: bool,
        seen: String,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let target = device_name(r).to_owned();
        let (reach, reach_value) = reach_step(r);
        let (list, list_value) = proof_step(&r["sessionList"]);
        let (send, send_value) = proof_step(&r["probe"]["message"]);
        let (read, read_value) = proof_step(&r["probe"]["read"]);
        let verdict = if stale {
            "Needs refresh"
        } else if r["state"] == "failed" {
            "Can't reach"
        } else if r["state"] == "live" {
            "Connected"
        } else {
            "Not checked yet"
        };
        let summary = format!(
            "Ghostex connection: {verdict}\nLast contact: {seen}\nReach: {reach_value}\nSession list: {list_value}\nDiagnostic send: {send_value}\nDiagnostic read: {read_value}"
        );
        let open = self.native_sidebar.checks.steps.contains(&key);
        let mut card = detail_card()
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(10.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(
                        div()
                            .text_color(state.1)
                            .child(crate::app::screenshot_mode::masked_string(state.0)),
                    )
                    .child(div().flex_1())
                    .child(
                        button("", 1000 + n, Look::Quiet, Some("titlebar/copy.svg"))
                            .px(px(7.))
                            .aria_label("Copy check results")
                            .on_click(cx.listener(move |app, _, _, cx| {
                                gpui_copy_to_clipboard(
                                    gpui::ClipboardItem::new_string(summary.clone()),
                                    cx,
                                );
                                app.native_sidebar.checks.notice =
                                    Some("Copied results without names, addresses or keys.".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().child(crate::app::screenshot_mode::masked_string(sentence(
                    r, stale,
                ))),
            )
            .child(muted(format!(
                "Last contact: {seen} · Route: {}",
                text(r, "route")
            )));
        if open {
            card = card
                .child(step_row(reach, format!("Reach {target}"), reach_value))
                .child(step_row(list, "Read its session list".into(), list_value))
                .child(step_row(send, "Send a test message".into(), send_value))
                .child(step_row(read, "Read it back".into(), read_value))
                .child(muted(
                    "These checks don’t run an agent or sign in over SSH.",
                ));
        }
        card.child(
            h_flex().child(
                button(
                    if open {
                        "Hide the checks"
                    } else {
                        "Show the 4 checks"
                    },
                    n,
                    Look::Quiet,
                    Some(if open {
                        "titlebar/chevron-up.svg"
                    } else {
                        "titlebar/chevron-down.svg"
                    }),
                )
                .ml(px(-8.))
                .aria_expanded(open)
                .on_click(cx.listener(move |app, _, _, cx| {
                    let steps = &mut app.native_sidebar.checks.steps;
                    if !steps.remove(&key) {
                        steps.insert(key.clone());
                    }
                    cx.notify();
                })),
            ),
        )
    }
}
