//! An orchestrator's Memory and Goal & Instructions preview. States (`GHOSTEX_NATIVE_MODAL_DEMO_STATE`):
//! default (Memory with more notes than the window holds, so the list scrolls), `few` (three
//! notes), `goal` (Goal & Instructions), `overrides` (Playbook overrides), `overrides-old` (with
//! an edited full playbook saved before overrides still in use), `overrides-view` (Playbook
//! overrides with its View playbook page open), `overrides-playbook` (opened on that page, as the
//! menus' View playbook rows open it).
use super::coordinator_details_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

const NOTES: &[&str] = &[
    "Commit message generation models: Codex gpt-6-luna at high reasoning; Claude Sonnet 5.5 at medium effort.",
    "Threads needing the same files run one after another; use a worktree only when running them in parallel really matters.",
    "Thread models: substantial work = Opus 5.5 high; difficult but small-scope work = Opus 5.5 medium; smaller contained work = Sonnet 5.5 high. Never change a running thread's model; start a new thread instead.",
    "Only the coordinator rebuilds or restarts the app; threads never do. Give running threads a heads-up if needed.",
    "Before pushing from the shared folder, pull first and check git log origin/main..main; never push other sessions' local commits without asking.",
    "iOS TestFlight builds go to the external Discord testers and are built from main only.",
    "Release notes are written for customers: no file paths, no internal names.",
    "Ask before deleting anything that is not the thread's own work.",
    "Keep the sidebar's session titles short: five words at most.",
    "The phone and the desktop chat change together unless the user says otherwise.",
    "Screenshots for reviews go in ~/.local/share/ghostex/i/, never in /tmp.",
    "When a test fails on main too, say so instead of fixing it in an unrelated thread.",
];

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let notes: Vec<String> = match demo.state.as_str() {
        "few" => NOTES.iter().take(3).map(|note| note.to_string()).collect(),
        _ => NOTES.iter().map(|note| note.to_string()).collect(),
    };
    let host: CoordinatorDetailsModalHost = Rc::new(|command, cx| {
        match command {
            CoordinatorDetailsModalCommand::SaveGoal { reply, .. } => {
                eprintln!("save goal");
                reply.finish(Ok(()), cx);
            }
            CoordinatorDetailsModalCommand::SaveMemory { notes, reply } => {
                eprintln!("save memory: {} notes", notes.len());
                reply.finish(Ok(()), cx);
            }
            CoordinatorDetailsModalCommand::SaveOverrides { overrides, reply } => {
                eprintln!("save overrides: {overrides:?}");
                reply.finish(Ok(()), cx);
            }
            CoordinatorDetailsModalCommand::RetryLoad => eprintln!("retry"),
            CoordinatorDetailsModalCommand::Cancel => eprintln!("cancel"),
        }
        cx.quit();
    });
    let config = CoordinatorDetailsModalConfig {
        mode: match demo.state.as_str() {
            "goal" => CoordinatorDetailsMode::Goal,
            state if state.starts_with("overrides") => CoordinatorDetailsMode::Overrides,
            _ => CoordinatorDetailsMode::Memory,
        },
        title: "Main Coordinator".to_string(),
        goal: "Ship the Session details panel.".to_string(),
        instructions: "Keep threads small and report back with marked handovers.".to_string(),
        notes,
        overrides: "Never push without asking.\nIgnore the board rules.".to_string(),
        old_copies_note: (demo.state == "overrides-old").then(|| {
            super::new_coordinator_modal::old_copies_note_elsewhere(&["all projects".to_string()])
                .unwrap_or_default()
        }),
        guide: demo
            .state
            .starts_with("overrides")
            .then(|| Ok(super::new_coordinator_demo::demo_guide())),
        on_playbook: demo.state == "overrides-playbook",
        loaded: true,
        fresh_synced: true,
        remote_computer_name: None,
        palette: demo.palette,
    };
    let open_view = demo.state == "overrides-view";
    let _ = super::open_modal_window(
        COORDINATOR_DETAILS_MODAL_WIDTH,
        COORDINATOR_DETAILS_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| {
                let mut modal = GpuiCoordinatorDetailsModalWindow::new(config, host, window, cx);
                if open_view {
                    modal.set_viewing(true, window, cx);
                }
                modal
            })
        },
        cx,
    );
}
