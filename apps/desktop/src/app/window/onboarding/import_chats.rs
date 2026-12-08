//! Step 2 of the onboarding, only when this computer has chats in Claude Code (the CLI or the
//! Claude desktop app) or T3 Code: what was found, imported with safe defaults in one click, with
//! a Customize section for the date range, the apps and folders that are gone.
//!
//! CDXC:ChatImport 2026-12-03 DECISION:
//! User (import page Q6002 A "Smart defaults + optional Customize", Q6003 A "Step 2: right after
//! Agents"): the step lists the found apps with their recent chats and projects, says "Last 30
//! days · Active folders only", and offers Skip for now beside Import N chats; Customize... opens
//! the range, the apps and the Active folders switch in place. A computer with none of the apps
//! never sees the step, and the step count says 3 instead of 4 (mod.rs `step_number`). gxserver
//! counts and imports (server/src/chat_import/), as for the Import Chats window
//! (window/import_chats_modal.rs).

use super::primitives::*;
use super::stage::*;
use super::{GpuiOnboardingWindow, interact};
use crate::app::gx_store::gx_rpc;
use gpui::prelude::FluentBuilder as _;
use gpui::{AnyElement, Context, IntoElement, ParentElement as _, Styled as _, div};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const SCAN: &str = "/api/scanImportableChats";
const RANGES: [(&str, &str); 3] = [
    ("7d", "Last 7 days"),
    ("30d", "Last 30 days"),
    ("all", "All time"),
];

#[derive(Default)]
pub(crate) struct ImportStepState {
    /// The count with the step's filters, for every app together.
    scan: Option<Value>,
    /// The same count for the Claude apps and for T3 Code alone (their projects).
    claude: Option<Value>,
    t3: Option<Value>,
    /// Bumped with every new count, so an older answer is dropped.
    generation: u64,
    pub(crate) customize: bool,
    range: &'static str,
    claude_off: bool,
    t3_off: bool,
    include_missing: bool,
    /// The import's progress while it runs and once it ended.
    progress: Option<Value>,
}

impl ImportStepState {
    pub(crate) fn new() -> Self {
        Self {
            range: "30d",
            ..Self::default()
        }
    }

    /// The step shows: gxserver read the apps and found at least one of them.
    pub(crate) fn available(&self) -> bool {
        self.scan
            .as_ref()
            .is_some_and(|scan| scan["allowed"] == true && scan["detected"] == true)
    }

    fn params(&self, sources: &[&str]) -> Value {
        let sources: Vec<&str> = sources
            .iter()
            .copied()
            .filter(|source| match *source {
                "t3Code" => !self.t3_off,
                _ => !self.claude_off,
            })
            .collect();
        json!({
            "sources": sources,
            "range": self.range,
            "skipDuplicates": true,
            "includeMissingFolders": self.include_missing,
        })
    }
}

const CLAUDE_SOURCES: [&str; 2] = ["claudeCode", "claudeDesktop"];
const ALL_SOURCES: [&str; 3] = ["claudeCode", "claudeDesktop", "t3Code"];

fn chats_word(count: u64) -> String {
    if count == 1 {
        "1 chat".to_string()
    } else {
        format!("{count} chats")
    }
}

fn projects_word(count: usize) -> String {
    if count == 1 {
        "1 project".to_string()
    } else {
        format!("{count} projects")
    }
}

impl GpuiOnboardingWindow {
    /// Counts the chats with the step's filters: for every app, and for each app on its own.
    pub(super) fn count_import_chats(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.import_step.generation += 1;
        let generation = self.import_step.generation;
        let asks = [
            ("all", self.import_step.params(&ALL_SOURCES)),
            ("claude", {
                let mut params = self.import_step.params(&CLAUDE_SOURCES);
                params["sources"] = json!(CLAUDE_SOURCES);
                params
            }),
            ("t3", {
                let mut params = self.import_step.params(&["t3Code"]);
                params["sources"] = json!(["t3Code"]);
                params
            }),
        ];
        for (which, mut params) in asks {
            params["refresh"] = json!(refresh && which == "all");
            cx.spawn(async move |this, cx| {
                let Ok(scan) = gx_rpc(None, SCAN, params).await else {
                    return;
                };
                let _ = this.update(cx, |this, cx| {
                    if this.import_step.generation != generation {
                        return;
                    }
                    match which {
                        "all" => this.import_step.scan = Some(scan),
                        "claude" => this.import_step.claude = Some(scan),
                        _ => this.import_step.t3 = Some(scan),
                    }
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn import_chats_total(&self) -> u64 {
        self.import_step
            .scan
            .as_ref()
            .and_then(|scan| scan["chats"].as_u64())
            .unwrap_or(0)
    }

    fn start_import_chats(&mut self, cx: &mut Context<Self>) {
        if self.import_step.progress.is_some() || self.import_chats_total() == 0 {
            return;
        }
        let params = self.import_step.params(&ALL_SOURCES);
        self.import_step.progress = Some(json!({
            "state": "running",
            "done": 0,
            "total": self.import_chats_total(),
        }));
        cx.notify();
        cx.spawn(async move |this, cx| {
            if let Err(error) = gx_rpc(None, "/api/startChatImport", params).await {
                let _ = this.update(cx, |this, cx| {
                    this.import_step.progress = None;
                    this.show_warning_toast(error.message, cx);
                });
                return;
            }
            crate::app::native_sidebar::import_card::note_imported();
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let Ok(progress) = gx_rpc(None, "/api/readChatImportProgress", json!({})).await
                else {
                    continue;
                };
                let ended = progress["state"] != "running";
                let alive = this
                    .update(cx, |this, cx| {
                        this.import_step.progress = Some(progress);
                        cx.notify();
                    })
                    .is_ok();
                if ended || !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn change_import_filters(
        &mut self,
        cx: &mut Context<Self>,
        change: impl FnOnce(&mut super::import_chats::ImportStepState),
    ) {
        if self.import_step.progress.is_some() {
            return;
        }
        change(&mut self.import_step);
        self.count_import_chats(false, cx);
        cx.notify();
    }

    fn import_source_row(
        &mut self,
        s: S,
        now: Instant,
        source: &'static str,
        divided: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let scan = match source {
            "t3Code" => self.import_step.t3.as_ref(),
            _ => self.import_step.claude.as_ref(),
        }?;
        let detected = scan["sources"].as_array().into_iter().flatten().any(|row| {
            row["detected"] == true
                && match source {
                    "t3Code" => row["id"] == "t3Code",
                    _ => row["id"] != "t3Code",
                }
        });
        if !detected {
            return None;
        }
        let chats = scan["chats"].as_u64().unwrap_or(0);
        let projects = scan["projects"].as_array().map_or(0, Vec::len);
        let (name, detail) = match source {
            "t3Code" => (
                "T3 Code",
                format!("{} \u{b7} {}", chats_word(chats), projects_word(projects)),
            ),
            _ => (
                "Claude Code & Desktop",
                format!("{chats} recent \u{b7} {}", projects_word(projects)),
            ),
        };
        let logo = if source == "t3Code" {
            div()
                .size(s.px(34.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(s.px(ONBOARDING_RADIUS_SMALL))
                .border_1()
                .border_color(white(0.16))
                .bg(white(0.06))
                .child(
                    gpui::svg()
                        .path("modals/import-chats/t3-code.svg")
                        .size(s.px(26.0))
                        .text_color(hex(0xf1f4f9)),
                )
                .into_any_element()
        } else {
            div()
                .size(s.px(34.0))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    gpui::svg()
                        .path("agent-icons/claude.svg")
                        .size(s.px(28.0))
                        .text_color(hex(agent_logo_color("claude"))),
                )
                .into_any_element()
        };
        let customize = self.import_step.customize;
        let on = match source {
            "t3Code" => !self.import_step.t3_off,
            _ => !self.import_step.claude_off,
        };
        let switch = customize.then(|| {
            let key = format!("onboarding-import-source-{source}");
            let thumb = self.thumb(&key, on, now);
            self.control(
                s,
                toggle(s, key.clone(), on, thumb, ToggleSize::Lg, false),
                key,
                interact::Ring::new(17.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                move |this, _, cx| {
                    cx.stop_propagation();
                    this.change_import_filters(cx, |step| match source {
                        "t3Code" => step.t3_off = !step.t3_off,
                        _ => step.claude_off = !step.claude_off,
                    });
                },
            )
            .into_any_element()
        });
        Some(
            div()
                .flex()
                .items_center()
                .gap(s.px(16.0))
                .py(s.px(16.0))
                .px(s.px(22.0))
                .when(divided, |this| this.border_t_1().border_color(white(0.06)))
                .when(!on, |this| this.opacity(0.55))
                .child(logo)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(nm(s, 16.5, 500.0).child(name))
                        .child(ss(s, 13.0).mt(s.px(3.0)).child(detail)),
                )
                .children(switch)
                .into_any_element(),
        )
    }

    pub(super) fn render_import_chats(
        &mut self,
        s: S,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        let step = self.step_number(IMPORT_PANEL);
        out.push(
            eyebrow(
                s,
                46.0,
                114.0,
                None,
                &format!("Step {step} \u{b7} Import chats"),
            )
            .into_any_element(),
        );
        out.push(
            heading(
                s,
                46.0,
                140.0,
                676.0,
                48.0,
                "Pick up where",
                Some("you left off."),
                false,
            )
            .into_any_element(),
        );
        out.push(
            sub(s, 46.0, 260.0, 650.0, 16.0, false)
                .child(
                    "We found existing chats on this computer. Bring recent ones straight into \
                     Ghostex.",
                )
                .into_any_element(),
        );

        let claude_row = self.import_source_row(s, now, "claudeCode", false, cx);
        let claude_shown = claude_row.is_some();
        let t3_row = self.import_source_row(s, now, "t3Code", claude_shown, cx);
        let card_rows = usize::from(claude_shown) + usize::from(t3_row.is_some());
        let card = glass(s)
            .absolute()
            .left(s.px(46.0))
            .top(s.px(344.0))
            .w(s.px(670.0))
            .overflow_hidden()
            .flex()
            .flex_col()
            .children(claude_row)
            .children(t3_row);
        out.push(card.into_any_element());

        let below = 344.0 + 18.0 + card_rows as f32 * 72.0;
        let range_label = RANGES
            .iter()
            .find(|(id, _)| *id == self.import_step.range)
            .map_or("Last 30 days", |(_, label)| *label);
        let summary = if self.import_step.include_missing {
            format!("{range_label} \u{b7} Folders that are gone come in read-only")
        } else {
            format!("{range_label} \u{b7} Active folders only")
        };
        let progress = self.import_step.progress.clone();
        match &progress {
            Some(progress) => {
                let number = |key: &str| progress[key].as_u64().unwrap_or(0);
                let (done, total) = (number("done"), number("total"));
                let running = progress["state"] == "running";
                let line = if running {
                    format!("Importing {done} of {total}...")
                } else {
                    format!(
                        "Imported {}. They're in your sidebar, each in its project.",
                        chats_word(number("imported") + number("refreshed"))
                    )
                };
                let share = if total == 0 {
                    1.0
                } else {
                    done as f32 / total as f32
                };
                out.push(
                    abs(s, 46.0, below, Some(670.0), None)
                        .flex()
                        .flex_col()
                        .gap(s.px(10.0))
                        .child(ss(s, 14.0).child(line))
                        .child(
                            div()
                                .w_full()
                                .h(s.px(6.0))
                                .rounded(s.px(3.0))
                                .bg(white(0.08))
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(if running { share } else { 1.0 }))
                                        .rounded(s.px(3.0))
                                        .bg(white(0.5)),
                                ),
                        )
                        .into_any_element(),
                );
            }
            None => {
                let customize = self.import_step.customize;
                out.push(
                    abs(s, 46.0, below, Some(670.0), None)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(ss(s, 14.0).child(summary))
                        .child(self.control(
                            s,
                            ghost(
                                s,
                                "onboarding-import-customize",
                                if customize {
                                    "Hide options"
                                } else {
                                    "Customize..."
                                },
                                14.0,
                                false,
                            ),
                            "onboarding-import-customize",
                            interact::Ring::new(8.0, 1.0),
                            interact::Keys::EnterSpace,
                            cx,
                            |this, _, cx| {
                                this.import_step.customize = !this.import_step.customize;
                                cx.notify();
                            },
                        ))
                        .into_any_element(),
                );
                if customize {
                    out.push(self.render_import_customize(s, now, below + 52.0, cx));
                }
            }
        }

        let total = self.import_chats_total();
        let running = progress
            .as_ref()
            .is_some_and(|progress| progress["state"] == "running");
        let finished = progress.is_some() && !running;
        let mut foot = foot_actions(s, IMPORT_PANEL);
        if !finished {
            foot = foot.child(self.control(
                s,
                ghost(s, "onboarding-import-skip", "Skip for now", 15.5, running),
                "onboarding-import-skip",
                interact::Ring::new(8.0, 1.0),
                interact::Keys::EnterSpace,
                cx,
                |this, _, cx| this.go(PERMISSIONS_PANEL, cx),
            ));
        }
        let (label, disabled) = if finished {
            ("Next".to_string(), false)
        } else if running {
            ("Importing...".to_string(), true)
        } else {
            (format!("Import {}", chats_word(total)), total == 0)
        };
        foot = foot.child(self.control(
            s,
            cta(
                s,
                "onboarding-import-go",
                label,
                true,
                finished,
                disabled,
                CtaSize::Foot,
            ),
            "onboarding-import-go",
            interact::Ring::new(10.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            move |this, _, cx| {
                if finished {
                    this.go(PERMISSIONS_PANEL, cx);
                } else {
                    this.start_import_chats(cx);
                }
            },
        ));
        out.push(foot.into_any_element());
        out
    }

    /// Customize...: the date range, and whether chats whose folder is gone come in read-only.
    /// (Each app's switch is on its row while this is open.)
    fn render_import_customize(
        &mut self,
        s: S,
        now: Instant,
        top: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pills: Vec<AnyElement> = RANGES
            .iter()
            .map(|(id, label)| {
                let picked = self.import_step.range == *id;
                let key = format!("onboarding-import-range-{id}");
                let id = *id;
                self.control(
                    s,
                    cta(s, key.clone(), *label, picked, false, false, CtaSize::Small),
                    key,
                    interact::Ring::new(10.0, 1.0),
                    interact::Keys::EnterSpace,
                    cx,
                    move |this, _, cx| this.change_import_filters(cx, |step| step.range = id),
                )
                .into_any_element()
            })
            .collect();
        let missing = self.import_step.include_missing;
        let thumb = self.thumb("onboarding-import-missing", !missing, now);
        let folders = self.control(
            s,
            toggle(
                s,
                "onboarding-import-missing",
                !missing,
                thumb,
                ToggleSize::Lg,
                false,
            ),
            "onboarding-import-missing",
            interact::Ring::new(17.0, 1.0),
            interact::Keys::EnterSpace,
            cx,
            |this, _, cx| {
                cx.stop_propagation();
                this.change_import_filters(cx, |step| step.include_missing = !step.include_missing);
            },
        );
        abs(s, 46.0, top, Some(670.0), None)
            .flex()
            .flex_col()
            .gap(s.px(16.0))
            .child(div().flex().gap(s.px(10.0)).children(pills))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(s.px(16.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(nm(s, 15.0, 500.0).child("Active folders only"))
                            .child(ss(s, 13.0).mt(s.px(3.0)).child(
                                "Off: chats whose folder is gone come in as read-only history.",
                            )),
                    )
                    .child(folders),
            )
            .into_any_element()
    }
}
