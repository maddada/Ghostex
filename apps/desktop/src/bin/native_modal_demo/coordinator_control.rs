//! Coordinator Control Panel preview (`GHOSTEX_NATIVE_MODAL_DEMO=coordinator-control`).
//! Opens the existing **Memory** page (tab 2) showing generic event-triggered **Standing rules**
//! right above **Memory notes** (zero new Control Panel tabs).
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`):
//! - `memory` (default): Standing rules (After merge, After any task finishes, Always) + Memory.
//! - `memory-review`: Review changes diff showing plain Standing rule labels.

use super::coordinator_control::{ControlPanel, PanelAction};
use super::settings_modal::{SETTINGS_MODAL_HEIGHT, SETTINGS_MODAL_WIDTH};
use gpui::{App, AppContext as _};
use serde_json::{Value, json};
use std::rc::Rc;

pub(crate) fn demo_read_payload() -> Value {
    json!({
        "revision": "demo-rev-1",
        "draft": {
            "config": {
                "profile": "default",
                "rules": [],
                "fallback": {
                    "agent": "codex",
                    "model": "gpt-5.4",
                    "reasoning": "high",
                    "machine": "default"
                },
                "workItems": true,
                "inboxAndPages": true,
                "autoHeal": true,
                "reminders": true,
                "replyLengthCheck": true,
                "blockSubagents": true,
                "stepLines": true
            },
            "goal": "Ship verified Ghostex changes across MacBook 16 and m7-arch.",
            "instructions": "",
            "sharedMemory": [
                "Number only top-level headings on Live pages; never number cards, options, or pictures.",
                "Use box-build on cloud boxes for Ghostex compiles and tests instead of heavy local builds."
            ],
            "sharedStandingRules": [
                {
                    "id": "PSR1",
                    "when": "always",
                    "text": "Put non-UI work on Antigravity Neon High/XHigh and UI work on Claude Opus.",
                    "confirmed": true
                },
                {
                    "id": "PSR2",
                    "when": "after-merge",
                    "text": "Rebuild MacBook 16 first, then m7-arch, with serial health-checked restarts.",
                    "confirmed": false,
                    "confirmTag": "Q15"
                }
            ],
            "memory": [
                "Keep sidebar session titles short (3 to 5 words)."
            ],
            "standingRules": [
                {
                    "id": "SR1",
                    "when": "after-merge",
                    "text": "Rebuild MacBook 16 first, then m7-arch, with serial health-checked restarts (app restarts over active SSH allowed on MacBook 16).",
                    "confirmed": true
                },
                {
                    "id": "SR2",
                    "when": "after-done",
                    "text": "Post a 2-line update with its link to #product-updates in Slack when a customer task finishes.",
                    "confirmed": false,
                    "confirmTag": "Q14"
                },
                {
                    "id": "SR3",
                    "when": "always",
                    "text": "Always check phone width before showing a UI preview.",
                    "confirmed": true
                }
            ],
            "firstRequest": ""
        },
        "computers": {
            "host": "S1u",
            "main": "S1u",
            "rows": [
                { "id": "Smac16", "name": "MacBook 16", "available": true },
                { "id": "S1u", "name": "m7-arch", "available": true }
            ]
        },
        "shared": { "work": "" },
        "pending": {},
        "agents": [],
        "hardGuards": {
            "requireUiApprovalBeforeMerge": true,
            "serialHealthCheckedRestarts": true,
            "autopilotDraftOnly": true
        }
    })
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let host: Rc<dyn Fn(PanelAction, &mut App)> = Rc::new(|_, cx| cx.quit());
    let palette = demo.palette;
    let is_review = demo.state == "memory-review";
    let _ = super::open_modal_window(
        SETTINGS_MODAL_WIDTH,
        SETTINGS_MODAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                let mut panel = ControlPanel::new(
                    palette,
                    host,
                    None,
                    json!({ "projectId": "Ptest", "sessionId": "Gcoord" }),
                    None,
                    None,
                    None,
                    window,
                    cx,
                );
                panel.set_initial_tab(2);
                if is_review {
                    cx.spawn(async move |view, cx| {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(80))
                            .await;
                        let mut edited = demo_read_payload()["draft"].clone();
                        edited["sharedStandingRules"]
                            .as_array_mut()
                            .unwrap()
                            .push(json!({
                                "id": "",
                                "when": "before-done",
                                "text": "Verify combined behavior on a throwaway gxserver before marking Done.",
                                "confirmed": true
                            }));
                        edited["standingRules"].as_array_mut().unwrap().push(json!({
                            "id": "",
                            "when": "after-approval",
                            "text": "Merge UI-approved branches to main promptly without re-asking per commit.",
                            "confirmed": true
                        }));
                        let _ = view.update(cx, |this, cx| {
                            this.open_review_with_draft(edited, cx);
                        });
                    })
                    .detach();
                }
                panel
            })
        },
        cx,
    );
}
