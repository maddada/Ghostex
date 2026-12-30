//! Whether each computer on the Devices page is free or in use, and its readings when opened.
//! gxserver writes the words and rows (`/api/listComputerStates`, server/src/free_computers/), so
//! the page, `ghostex computers` and the phone say the same.
//!
//! CDXC:FreeComputers 2026-12-23 DECISION:
//! User, answering "Knowing which computers are free for agents": each line under Your computers gains "Free, away since 14:46" or "In use since 14:05", and opening a computer shows its processor, memory, storage, graphics card, power and what runs there. The line itself opens them: the rest of the row stays the Agent access switch (switch rows toggle from anywhere, 2026-11-06).
use super::look::dot;
use super::*;
use crate::app::gx_store::gx_rpc_with_timeout;
use crate::app::window::native_modal_kit::{PressExt as _, bind_press, stopping_press};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

/// Every computer reads itself this often.
const READ_AGAIN_AFTER: Duration = Duration::from_secs(15);

/// The line of a computer whose Ghostex is too old for the mesh.
pub(super) const NEEDS_UPDATE: &str = "Needs a Ghostex update";

#[derive(Default)]
pub(super) struct Panel {
    /// `/api/listComputerStates`' rows.
    states: Vec<Value>,
    /// The computer whose readings are shown, by server id.
    open: Option<String>,
    /// Which open Devices page is reading them.
    polling: Option<u64>,
}

impl Panel {
    /// What a page opened again starts with.
    pub(super) fn known(self) -> Self {
        Self {
            states: self.states,
            ..Default::default()
        }
    }

    /// The newest reading of a computer, when it is less than a minute old.
    fn current(&self, server: &str) -> Option<&Value> {
        self.states
            .iter()
            .find(|row| row["serverId"] == server && row["state"].is_string())
    }

    /// `line` with whether the computer is in use: in place of a bare "Online", after anything
    /// else.
    pub(super) fn line(&self, server: Option<&str>, line: String) -> String {
        // An older Ghostex reports no use; its line asks for the update, unless the row already does.
        let Some(state) = server
            .and_then(|server| {
                self.current(server).or_else(|| {
                    self.states.iter().find(|row| {
                        row["serverId"] == server
                            && row["olderGhostex"] == true
                            && line != NEEDS_UPDATE
                    })
                })
            })
            .and_then(|row| row["line"].as_str())
            .map(ghostex_i18n::tr_sent)
        else {
            return line;
        };
        if line == "Online" {
            return state;
        }
        let mut letters = state.chars();
        let first = letters.next().map(|c| c.to_ascii_lowercase());
        format!(
            "{} · {}{}",
            ghostex_i18n::tr(&line),
            first.map(String::from).unwrap_or_default(),
            letters.as_str()
        )
    }
}

impl GhostexGpuiApp {
    /// Reads every computer now and again while Devices is open.
    pub(super) fn poll_computer_use(&mut self, cx: &mut Context<Self>) {
        static PAGES: AtomicU64 = AtomicU64::new(0);
        if self.native_sidebar.checks.uses.polling.is_some() {
            return;
        }
        let page = Some(PAGES.fetch_add(1, Ordering::Relaxed));
        self.native_sidebar.checks.uses.polling = page;
        cx.spawn(async move |this, cx| {
            loop {
                // A gxserver older than this has no readings: the lines stay as they were.
                let answer = gx_rpc_with_timeout(
                    None,
                    "/api/listComputerStates",
                    json!({}),
                    Duration::from_secs(20),
                )
                .await;
                let open = this.update(cx, |app, cx| {
                    let checks = &mut app.native_sidebar.checks;
                    if checks.uses.polling != page {
                        return false;
                    }
                    let states = answer
                        .ok()
                        .and_then(|answer| answer["computers"].as_array().cloned())
                        .unwrap_or_default();
                    if checks.uses.states != states {
                        checks.uses.states = states;
                        cx.notify();
                    }
                    if !checks.open {
                        checks.uses.polling = None;
                    }
                    checks.open
                });
                if !matches!(open, Ok(true)) {
                    return;
                }
                Self::read_waiting_asks(&this, cx).await;
                cx.background_executor().timer(READ_AGAIN_AFTER).await;
            }
        })
        .detach();
    }

    /// A computer's name with its line, which opens its readings when it has any, and the dot before
    /// it. `main` marks the main computer.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn name_and_use(
        &self,
        c: &Checks,
        server: Option<&str>,
        name: &str,
        line: String,
        color: Option<gpui::Hsla>,
        main: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let title = || {
            h_flex()
                .min_w_0()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(crate::app::screenshot_mode::masked_string(name.to_owned())),
                )
                .when(main, |title| title.child(super::mesh_card::main_tag()))
        };
        let under = || {
            h_flex()
                .min_w_0()
                .items_center()
                .gap(px(6.))
                .children(color.map(dot))
        };
        let Some(server) = server.filter(|server| c.uses.current(server).is_some()) else {
            let line = c.uses.line(server, line);
            return v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(1.))
                .child(title())
                .child(under().child(muted(line).text_color(quiet_ink()).truncate()));
        };
        let open = c.uses.open.as_deref() == Some(server);
        let line = c.uses.line(Some(server), line);
        let ink = titlebar_active_text_color();
        let who = server.to_owned();
        let press = stopping_press(bind_press(cx, move |app: &mut Self, _, cx| {
            let uses = &mut app.native_sidebar.checks.uses;
            uses.open = (uses.open.as_ref() != Some(&who)).then(|| who.clone());
            cx.notify();
        }));
        v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(1.))
            .child(title())
            .child(
                under().child(
                    h_flex()
                        .id(gpui::ElementId::Name(
                            format!("computer-use-{server}").into(),
                        ))
                        .role(gpui::Role::Button)
                        .aria_label(format!("Readings of {name}"))
                        .aria_expanded(open)
                        .focusable()
                        .tab_stop(true)
                        .min_w_0()
                        .items_center()
                        .gap(px(4.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(ink.opacity(0.08)))
                        .focus_visible(move |s| s.bg(ink.opacity(0.12)))
                        .child(muted(line).text_color(quiet_ink()).truncate())
                        .child(div().flex_none().child(titlebar_svg_icon(
                            if open {
                                "titlebar/chevron-up.svg"
                            } else {
                                "titlebar/chevron-down.svg"
                            },
                            13.,
                            quiet_ink(),
                        )))
                        .on_bound_press(press),
                ),
            )
    }

    /// The readings of the opened computer, under its row.
    pub(super) fn readings(&self, c: &Checks, server: Option<&str>) -> Option<gpui::Div> {
        let server = server.filter(|server| c.uses.open.as_deref() == Some(*server))?;
        let facts = c.uses.current(server)?["facts"].as_array()?;
        Some(
            v_flex()
                .gap(px(6.))
                .pt(px(2.))
                .pb(px(12.))
                .children(facts.iter().map(|fact| {
                    h_flex()
                        .gap(px(12.))
                        .items_start()
                        .child(
                            muted(text(fact, "label").to_owned())
                                .w(px(130.))
                                .flex_none(),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .child(text(fact, "value").to_owned()),
                        )
                })),
        )
    }
}
