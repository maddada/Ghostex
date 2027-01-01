//! Preview of the downgrade window. States: `report` (the default), `written` (with "What's sent"
//! open), `sending`, `not-sent`, `refused`, `unsure`, `version`, `agent`, `kept`, `offline`, `loading`,
//! `copying`, `downloading`, `restarting`, `command`, `failed` and `arrived`. In the preview Send
//! report shows the versions, and Downgrade its progress; nothing is sent or installed.
use super::downgrade_modal::*;
use gpui::{App, AppContext as _, Context, Entity};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const WORDS: &str =
    "Since the update a chat stops as soon as it starts.\n\nI expected it to go on like before.";

fn row(version: &str, note: &str) -> VersionRow {
    VersionRow {
        version: version.to_string(),
        note: ghostex_i18n::tr(note).to_string(),
        usable: !note.starts_with("Not") && !note.starts_with("Needs"),
        opens_page: false,
        native_chats_sleep: version.starts_with("15.0") || version.starts_with("14."),
        mixes_accounts: version.starts_with("15.0") || version.starts_with("14."),
    }
}

fn versions(offline: bool) -> Vec<VersionRow> {
    match offline {
        true => vec![
            row("15.1.0", "On this computer"),
            row("15.0.2", "Needs internet"),
            row("15.0.1", "Needs internet"),
            row("14.3.0", "Needs internet"),
            row("14.2.0", "Not possible: could start a moved chat twice"),
        ],
        false => vec![
            row("15.1.0", "The one before · 318 MB"),
            row("15.0.2", "311 MB"),
            row("15.0.1", "311 MB"),
            row("14.3.0", "296 MB"),
            row("14.2.0", "Not possible: could start a moved chat twice"),
        ],
    }
}

fn going(at: usize, part: Option<f32>) -> DowngradeStep {
    let texts = [
        [
            "Downloading 15.1.0 · 134 of 318 MB",
            "15.1.0 downloaded and checked",
        ],
        ["Copying your data…", "Your data is copied"],
        ["Restarting…", "Restarting…"],
    ];
    let line = |(index, [now, done]): (usize, &[&str; 2])| ProgressLine {
        state: match index.cmp(&at) {
            std::cmp::Ordering::Less => StepState::Done,
            std::cmp::Ordering::Equal => StepState::Now,
            std::cmp::Ordering::Greater => StepState::Later,
        },
        text: match index < at {
            true => done.to_string(),
            false => now.to_string(),
        },
        part: part.filter(|_| index == at),
    };
    DowngradeStep::Going {
        to: "15.1.0".to_string(),
        lines: texts.iter().enumerate().map(line).collect(),
        can_cancel: at < 2,
    }
}

fn first_step(state: &str) -> DowngradeStep {
    match state {
        "sending" => DowngradeStep::Report { sending: true },
        "not-sent" => DowngradeStep::NotSent {
            why: "There is no connection to our server. Your report is kept, and Ghostex sends it later by itself.".to_string(),
            refused: false,
            unsure: false,
        },
        "refused" => DowngradeStep::NotSent {
            why: "Our server didn't accept it. You can change it and send it again, or go on without it.".to_string(),
            refused: true,
            unsure: false,
        },
        "unsure" => DowngradeStep::NotSent {
            why: "No answer came back. You can send it again, or go on without it.".to_string(),
            refused: false,
            unsure: true,
        },
        "version" => DowngradeStep::Version(Some(ReportNote::Sent)),
        "agent" | "loading" => DowngradeStep::Version(Some(ReportNote::AgentAdds)),
        "kept" | "offline" => DowngradeStep::Version(Some(ReportNote::Kept)),
        "copying" => going(1, None),
        "damaged" => going(2, None),
        "downloading" => going(0, Some(0.42)),
        "restarting" => going(2, None),
        "command" => DowngradeStep::Command {
            to: "15.1.0".to_string(),
            command: "sudo dnf downgrade -y https://github.com/maddada/Ghostex/releases/download/v15.1.0/ghostex-15.1.0.x86_64.rpm".to_string(),
            run_in_terminal: Some("linuxGoBack".to_string()),
            copied: false,
            starting: false,
        },
        "failed" => DowngradeStep::Failed {
            to: "15.1.0".to_string(),
            why: "The download broke off.".to_string(),
            again: true,
        },
        "arrived" => DowngradeStep::Arrived {
            from: "15.2.0".to_string(),
        },
        _ => DowngradeStep::Report { sending: false },
    }
}

type Shown = Rc<RefCell<Option<Entity<DowngradeModalWindow>>>>;
type Change = Box<dyn FnOnce(&mut DowngradeModalWindow, &mut Context<DowngradeModalWindow>)>;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let state = demo.state.clone();
    let current = match state.as_str() {
        "arrived" => "15.1.0",
        _ => "15.2.0",
    };
    let config = DowngradeModalConfig {
        palette: demo.palette,
        current: current.to_string(),
        step: first_step(&state),
        from_whats_new: true,
        github: String::new(),
        added: vec![
            "Ghostex 15.2.0, wants to go back to an older version. Before: 15.1.0.".to_string(),
            "Ubuntu 24.04.1 LTS (6.8.0-45-generic), x86_64, AppImage".to_string(),
        ],
        cleaned: Rc::new(|text| text.trim().to_string()),
        chats_go_on: true,
    };
    let shown: Shown = Rc::default();
    let host: DowngradeHost = {
        let (shown, state) = (shown.clone(), state.clone());
        Rc::new(move |command, cx: &mut App| {
            let state = state.clone();
            let update = {
                let shown = shown.clone();
                move |cx: &mut gpui::AsyncApp, change: Change| {
                    let view = shown.borrow().clone();
                    if let Some(view) = view {
                        view.update(cx, |view, cx| change(view, cx));
                    }
                }
            };
            cx.spawn(async move |cx| {
                let wait = Duration::from_millis(120);
                cx.background_executor().timer(wait).await;
                match command {
                    DowngradeCommand::LoadVersions if state != "loading" => {
                        let rows = versions(state == "offline");
                        update(
                            cx,
                            Box::new(move |view, cx| {
                                view.set_versions(
                                    Versions::Here(rows),
                                    Some("15.1.0".to_string()),
                                    cx,
                                )
                            }),
                        );
                    }
                    DowngradeCommand::Send(_) => {
                        update(
                            cx,
                            Box::new(|view, cx| {
                                view.show(DowngradeStep::Version(Some(ReportNote::AgentAdds)), cx)
                            }),
                        );
                    }
                    DowngradeCommand::SkipReport => {
                        update(
                            cx,
                            Box::new(|view, cx| {
                                view.show(DowngradeStep::Version(Some(ReportNote::Kept)), cx)
                            }),
                        );
                    }
                    DowngradeCommand::Start(_) => {
                        update(cx, Box::new(|view, cx| view.show(going(0, Some(0.42)), cx)));
                    }
                    DowngradeCommand::Cancel => {
                        update(
                            cx,
                            Box::new(|view, cx| view.show(DowngradeStep::Version(None), cx)),
                        );
                    }
                    DowngradeCommand::Close
                    | DowngradeCommand::BackToWhatsNew
                    | DowngradeCommand::RunInTerminal { .. } => cx.update(|cx| cx.quit()),
                    DowngradeCommand::LoadVersions => {}
                }
            })
            .detach();
        })
    };
    super::open_modal_window(
        DOWNGRADE_MODAL_WIDTH,
        DOWNGRADE_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            let view = cx.new(|cx| {
                let mut view = DowngradeModalWindow::new(config, host, window, cx);
                if state == "written" {
                    view.fill_in(WORDS, window, cx);
                }
                view.set_damaged_copy(state == "damaged", cx);
                view
            });
            *shown.borrow_mut() = Some(view.clone());
            view
        },
        cx,
    );
}
