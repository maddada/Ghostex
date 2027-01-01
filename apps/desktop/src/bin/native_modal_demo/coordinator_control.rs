//! Coordinator Control Panel preview (`GHOSTEX_NATIVE_MODAL_DEMO=coordinator-control`).
//! Opens the existing **Memory** page (tab 2) showing generic event-triggered **Standing rules**
//! right above **Memory notes** (zero new Control Panel tabs).
//! States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`):
//! - `memory` (default): Standing rules (After merge, After any task finishes, Always) + Memory.
//! - `thread-models`: Settings' kinds of work as this coordinator uses them, some changed here.
//! - `memory-review`: Review changes diff showing plain Standing rule labels.

use super::coordinator_control::{ControlPanel, PanelAction};
use super::settings_modal::{SETTINGS_MODAL_HEIGHT, SETTINGS_MODAL_WIDTH};
use gpui::{App, AppContext as _};
use serde_json::{Value, json};
use std::rc::Rc;

/// A saved model.
pub(crate) fn pick(model: &str, label: &str, effort: &str) -> Value {
    json!({
        "agent": "claude",
        "agentLabel": "Claude CLI",
        "model": model,
        "modelLabel": label,
        "effort": effort.to_lowercase(),
        "effortLabel": effort,
    })
}

fn codex(label: &str, effort: &str) -> Value {
    let mut row = pick(&label.to_lowercase().replace(' ', "-"), label, effort);
    row["agent"] = json!("codex");
    row["agentLabel"] = json!("Codex CLI");
    row
}

/// The kinds of work of Settings > Coordinators: the fixed ones and two own ones.
pub(crate) fn kinds() -> Value {
    json!([
        {
            "id": "large",
            "name": "Large and complex work",
            "models": [pick("opus", "Opus 5.6", "High"), codex("GPT 6.2 Sol", "High"), pick("fable", "Fable 5.2", "High")],
        },
        { "id": "hard", "name": "Hard, focused work", "models": [pick("opus", "Opus 5.6", "Medium")] },
        {
            "id": "simple",
            "name": "Simple work",
            "models": [pick("sonnet", "Sonnet 5.6", "Low"), codex("GPT 6.2 Sol", "Low")],
            "mostLeft": true,
        },
        {
            "id": "kind-writing",
            "name": "Writing",
            "when": "Articles, product texts and emails",
            "models": [pick("fable", "Fable 5.2", "High"), codex("GPT 6.2 Sol", "High")],
        },
        {
            "id": "kind-review",
            "name": "Review",
            "when": "Checking work that is finished",
            "models": [codex("GPT 6.2 Sol", "High"), pick("sonnet", "Sonnet 5.6", "High")],
            "otherProvider": true,
            "computer": "auto",
        },
    ])
}

/// Opus has no room for two days.
pub(crate) fn no_room() -> Value {
    json!([{
        "agent": "claude",
        "model": "opus",
        "until": (chrono::Utc::now() + chrono::Duration::hours(50)).to_rfc3339(),
        "signedOut": false,
    }])
}

pub(crate) fn demo_read_payload() -> Value {
    json!({
        "revision": "demo-rev-1",
        "draft": {
            "config": {
                "profile": "default",
                "work": [
                    { "id": "hard", "models": [codex("GPT 6.2 Sol", "High"), pick("opus", "Opus 5.6", "Medium")] },
                    { "id": "kind-writing", "unused": true, "when": "Articles, product texts and emails" },
                    {
                        "id": "kind-photos",
                        "name": "Product photos",
                        "when": "Cutting out and naming photos of the shop",
                        "models": [pick("sonnet", "Sonnet 5.6", "Medium")],
                        "only": true,
                    },
                ],
                "lowUsage": { "choice": "ask" },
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
        "computerRules": [
            { "name": "Studio", "serverId": "S1a", "rule": "always", "local": true, "offline": false },
            { "name": "Attic box", "serverId": "S2b", "rule": "away", "local": false, "offline": false },
        ],
        "shared": {
            "allKinds": kinds(),
            "carryOn": true,
            "lowUsage": { "choice": "switch", "otherAgent": "codex" },
        },
        "noRoom": no_room(),
        "profiles": {},
        "defaults": { "continueWorkers": true, "closeFinished": true, "sections": [] },
        "pending": {},
        "agents": [
            { "agentId": "claude", "name": "Claude CLI", "icon": "claude", "models": [] },
            { "agentId": "codex", "name": "Codex CLI", "icon": "codex", "models": [] },
        ],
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
    let tab = if demo.state == "thread-models" { 0 } else { 2 };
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
                panel.set_initial_tab(tab);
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
