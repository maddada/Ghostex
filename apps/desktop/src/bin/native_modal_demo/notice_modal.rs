//! Preview host for the notice modal: every toast that used to carry a button, in the words the
//! app raises it with. States: `approval-remote` (default, a plain Approve), `approval-local`,
//! `approval-presence` (Settings > Permissions' switch on), `approval-pairing` (a computer joining,
//! "Let m7-arch connect to M7-Desktop?"), `approval-link` (a server link, "Let m7-arch link its
//! agents with this Mac?", opening with Deny focused; `GHOSTEX_NATIVE_MODAL_DEMO_KEYS=tab` shows
//! Approve focused), `approval-phone` ("Add iPhone 17 to this Mac?"), `approval-mesh-on`, `-off`,
//! `-add` and `-remove` (a phone asking to change the mesh, worded by `plain_ask`), `account`,
//! `setup-failed` (a failed install: Retry and Copy details), `approve-elsewhere` (its button names two computers with long names), `agent-not-installed` (Pick another agent and Install Codex), `views-off`, `files-off`, `sync-undo`, `chief-undo`, `homebrew`, `remote-copy-path`,
//! `file-too-big`, `display-scale`, `linux-update`, `terminal-error`, `terminal-folder-missing`, `terminal-gone`,
//! `terminal-unreachable`, `git-error`, `gxserver-failed`, `queue`
//! (three waiting: "1 of 3"), `copied` (Copy details just pressed). Every click is printed and the
//! queue moves on, as in the app. `remote-screen-ask` is Remote screen's ask-once prompt (Decline,
//! Allow once, Always allow; app/remote_screen_state.rs).
use super::notice_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

fn item(
    id: &str,
    tone: NoticeModalTone,
    title: &str,
    message: &str,
    action: Option<&str>,
    copy: Option<&str>,
) -> NoticeModalItem {
    NoticeModalItem {
        id: id.to_string(),
        tone,
        title: title.to_string(),
        message: Some(message.to_string()),
        source: Vec::new(),
        action_label: action.map(str::to_string),
        deny_label: None,
        copy_text: copy.map(str::to_string),
        hint: None,
        middle_label: None,
        middle_lasts: false,
        pairing: None,
    }
}

fn approval(id: &str, message: &str, asker: &str, computer: &str, hint: &str) -> NoticeModalItem {
    NoticeModalItem {
        source: vec![
            ("Asked by".to_string(), asker.to_string()),
            ("Computer".to_string(), computer.to_string()),
        ],
        // A plain Approve says nothing more; the hint shows only with Settings > Permissions' switch on.
        hint: (!hint.is_empty()).then(|| hint.to_string()),
        ..item(
            id,
            NoticeModalTone::Approval,
            // As the app titles them (owner_security/ui.rs `approval_title`).
            if message.starts_with("Pair ") {
                "Is this your phone?"
            } else {
                "Approval needed"
            },
            message,
            Some("Approve"),
            None,
        )
    }
}

fn case(state: &str) -> NoticeModalItem {
    use NoticeModalTone::*;
    match state {
        "approval-local" => approval(
            "approval-local",
            "Turn on Easy Connect.",
            "Fix login bug",
            "This computer",
            "",
        ),
        // Settings > Permissions' "Require Touch ID or your password to approve" is on.
        "approval-presence" => approval(
            "approval-presence",
            "Pair an iPhone that calls itself \"Mo's iPhone\". Approve only if the phone shows PIN: H4W8PC.",
            "A new phone",
            "This computer",
            "Approve asks for Touch ID or your password first.",
        ),
        // A computer joining a computer this Mac owns (notice_modal_host.rs `notice_item` reads
        // it from gxserver's sentence with `ghostex_gx_protocol::plain_ask`).
        "approval-pairing" => NoticeModalItem {
            source: Vec::new(),
            message: Some("It can then open your chats and terminals on M7-Desktop.".to_string()),
            middle_label: None,
            middle_lasts: false,
            pairing: Some(NoticeModalPairing {
                name: String::new(),
                kind_label: String::new(),
                phone: false,
                pin: Some("K7M4QX".to_string()),
                words: Vec::new(),
                check: "Approve only if m7-arch shows the same PIN.".to_string(),
            }),
            ..item(
                "approval-pairing",
                Approval,
                "Let m7-arch connect to M7-Desktop?",
                "",
                Some("Approve"),
                None,
            )
        },
        // A request only its owner can answer, from a computer with a 40 character name.
        "approve-elsewhere" => NoticeModalItem {
            source: Vec::new(),
            message: Some("Let design-laptop connect to workstation-in-the-back-office-3rd-floor-1? Approve it in Ghostex on the computer or phone that owns workstation-in-the-back-office-3rd-floor-1.".to_string()),
            middle_label: None,
            middle_lasts: false,
            ..item(
                "approve-elsewhere",
                Info,
                "workstation-in-the-back-office-3rd-floor-1 asks for your approval",
                "",
                Some("Let design-laptop-on-the-ground-floor-by-door manage workstation-in-the-back-office-3rd-floor-1"),
                None,
            )
        },
        // The same from a computer whose Ghostex is older than 13.7.0: it has no PIN to show.
        "approval-older" => NoticeModalItem {
            source: Vec::new(),
            message: Some("It can then open your chats and terminals on M7-Desktop.".to_string()),
            middle_label: None,
            middle_lasts: false,
            pairing: Some(NoticeModalPairing {
                name: String::new(),
                kind_label: String::new(),
                phone: false,
                pin: None,
                words: vec!["harbor".into(), "koala".into(), "angle".into()],
                check: format!(
                    "Approve only if m7-arch shows the same words. {}",
                    ghostex_gx_protocol::plain_ask::OLDER_SHOWS_WORDS
                ),
            }),
            ..item(
                "approval-older",
                Approval,
                "Let m7-arch connect to M7-Desktop?",
                "",
                Some("Approve"),
                None,
            )
        },
        // A computer asking for a server link (`plain_ask`'s "link its agents" card).
        "approval-link" => NoticeModalItem {
            source: Vec::new(),
            message: Some(
                "Agents on m7-arch can then start, message and read agents on this Mac, and the two keep your synced settings the same. It gets no sign-in to this Mac."
                    .to_string(),
            ),
            middle_label: None,
            middle_lasts: false,
            pairing: Some(NoticeModalPairing {
                name: String::new(),
                kind_label: String::new(),
                phone: false,
                pin: Some("R9P2VN".to_string()),
                words: Vec::new(),
                check: "Approve only if m7-arch shows the same PIN.".to_string(),
            }),
            ..item(
                "approval-link",
                Approval,
                "Let m7-arch link its agents with this Mac?",
                "",
                Some("Approve"),
                None,
            )
        },
        "approval-mesh-on" | "approval-mesh-off" | "approval-mesh-add" | "approval-mesh-remove" => {
            let kind = state.rsplit('-').next().unwrap_or_default();
            let change = match kind {
                "add" | "remove" => kind,
                _ => "access",
            };
            let request = serde_json::from_value(serde_json::json!({
                "id":state, "action":"meshChange", "summary":"", "paramsDigest":"", "nonce":"",
                "requestedBy":{"kind":"device","label":"Mo’s iPhone"},
                "createdAtMs":0, "expiresAtMs":0, "status":"pending",
                "meshChange":{"phone":"Mo’s iPhone", "change":change, "serverId":"S2", "name":"MacBook",
                    "on":(kind != "remove").then_some(kind != "off"), "mesh":"", "version":""},
            }));
            let ask = request.ok().and_then(|request| {
                ghostex_gx_protocol::plain_ask::plain_ask(&request, "this computer")
            });
            let ask = ask.expect("a mesh change is worded");
            let body = ask.body.unwrap_or_default();
            NoticeModalItem {
                source: Vec::new(),
                ..item(state, Approval, &ask.question, &body, Some("Approve"), None)
            }
        }
        // A phone asking to pair here.
        "approval-phone" => NoticeModalItem {
            source: Vec::new(),
            message: Some(
                "It can then use Ghostex on this Mac from anywhere, and approve asks like this one."
                    .to_string(),
            ),
            middle_label: None,
            middle_lasts: false,
            pairing: Some(NoticeModalPairing {
                name: String::new(),
                kind_label: String::new(),
                phone: true,
                pin: Some("H4W8PC".to_string()),
                words: Vec::new(),
                check: "Approve only if your phone shows the same PIN.".to_string(),
            }),
            ..item(
                "approval-phone",
                Approval,
                "Add iPhone 17 to this Mac?",
                "",
                Some("Approve"),
                None,
            )
        },
        // As app/notice_modal_host.rs builds it from the toast app/remote_screen_state.rs raises.
        "remote-screen-ask" => NoticeModalItem {
            deny_label: Some("Decline".to_string()),
            middle_label: Some("Allow once".to_string()),
            middle_lasts: false,
            ..item(
                "remote-screen-ask",
                Approval,
                "Allow screen control?",
                "Pixel 9 Pro wants to view and control this computer's screen. You can stop sharing at any time.",
                Some("Always allow"),
                None,
            )
        },
        "account" => item(
            "account",
            Warning,
            "Account unavailable",
            "“Fix login” (Claude) is on Claude account 3 (Work), which was removed from Ghostex.",
            Some("Open Accounts"),
            None,
        ),
        // What notice_modal_host.rs makes of the missing agent's notice (CDXC:AgentLauncher
        // 2026-12-09): Pick another agent beside Install Codex, no Close.
        "agent-not-installed" => NoticeModalItem {
            middle_label: Some("Pick another agent".to_string()),
            middle_lasts: false,
            ..item(
                "agent-not-installed",
                Warning,
                "Codex isn't installed",
                "Install it now, or pick another agent.",
                Some("Install Codex"),
                None,
            )
        },
        "views-off" => item(
            "views-off",
            Info,
            "No view to show file changes in",
            "Turn on the Changes view or VS Code in Settings > Extensions.",
            Some("Open Settings"),
            None,
        ),
        "files-off" => item(
            "files-off",
            Info,
            "The Files view is turned off",
            "Turn on Files in Settings > Extensions to browse remote projects.",
            Some("Open Settings"),
            None,
        ),
        "sync-undo" => item(
            "sync-undo",
            Info,
            "Changed on studio-mac",
            "Theme is “Light” from studio-mac, replacing “Dark” from this computer.",
            Some("Undo"),
            None,
        ),
        "chief-undo" => item(
            "chief-undo",
            Info,
            "Ghostex AI turned off",
            "Its chat and memory are kept. Turn it back on in Settings > Extensions.",
            Some("Undo"),
            None,
        ),
        "homebrew" => item(
            "homebrew",
            Warning,
            "Lazygit needs lazygit",
            "Lazygit opens the lazygit command in a terminal, and this computer does not have it. Install it with Homebrew below, then open Lazygit again.",
            Some("Install with Homebrew"),
            None,
        ),
        // A chat file on another computer over Files' 2 MB limit (remote_files.rs
        // `report_remote_chat_file_too_large`).
        "file-too-big" => item(
            "file-too-big",
            Warning,
            "File too big for Files",
            "This file is over 2 MB. Open it in VS Code instead.",
            Some("Open in VS Code"),
            None,
        ),
        "remote-copy-path" => item(
            "remote-copy-path",
            Warning,
            "Zed can't open a remote project",
            "It only opens folders on this computer. Copy the path to use it on the remote computer.",
            Some("Copy Path"),
            None,
        ),
        "display-scale" => item(
            "display-scale",
            Info,
            "Ghostex follows your display scale",
            "It now draws at your desktop's 150%, so your raised Scale makes everything extra large. Set Scale to 100%, or close this to keep it.",
            Some("Set to 100%"),
            None,
        ),
        "linux-update" => item(
            "linux-update",
            Warning,
            "Ghostex was not updated",
            "The AppImage could not be replaced: permission denied.",
            Some("Open download page"),
            Some("permission denied (os error 13)"),
        ),
        "terminal-error" | "copied" => item(
            "terminal-error",
            Warning,
            "Couldn't open this terminal",
            "Ghostex couldn't reconnect to it. Try again, or restart it from the sidebar.",
            None,
            Some("attach refused: zmx session gx-4f2a not found"),
        ),
        // The reasons app/terminal_open_failure.rs names (CDXC:AppModal 2026-11-19 there).
        "terminal-folder-missing" => item(
            "terminal-folder-missing",
            Warning,
            "This terminal's folder is missing",
            "/Users/story/dev/clients/acme-site no longer exists, so the terminal can't start there. Put the folder back, then open the terminal again.",
            None,
            Some("Session restore is blocked because its working directory is unavailable: /Users/story/dev/clients/acme-site"),
        ),
        "terminal-gone" => item(
            "terminal-gone",
            Warning,
            "This terminal no longer exists",
            "It was closed or removed. Pick another one in the sidebar.",
            None,
            Some("Session P1abc:G2def does not exist."),
        ),
        "terminal-unreachable" => item(
            "terminal-unreachable",
            Warning,
            "Ghostex isn't responding",
            "Its background service didn't answer. Wait a moment and open the terminal again, or restart Ghostex.",
            None,
            Some("gxserver is not reachable on 127.0.0.1:58744."),
        ),
        // A failed setup step (CDXC:Onboarding 2026-12-08 in helpers/os_cli/setup_failure.rs).
        "setup-failed" => item(
            "setup-failed",
            Warning,
            "Cua Driver skill install failed",
            "Couldn't reach the download server. Check your internet connection, then try again.",
            Some("Retry"),
            Some(
                "Step: Cua Driver skill install\nResult: exit code 6\nCommand: cua-driver skills install\n\nOutput:\ncurl: (6) Could not resolve host: github.com",
            ),
        ),
        "git-error" => item(
            "git-error",
            Error,
            "Push didn't finish",
            "Git reported a problem. Copy details has what it said.",
            None,
            Some("! [rejected] main -> main (fetch first)"),
        ),
        "gxserver-failed" => item(
            "gxserver-failed",
            Error,
            "Ghostex couldn't start",
            "It stopped while starting. Quit and reopen Ghostex; Copy details has what went wrong.",
            None,
            Some("gxserver exited with status 1"),
        ),
        _ => approval(
            "approval-remote",
            "Pair an iPhone that calls itself \"Mo's iPhone\". Approve only if the phone shows PIN: H4W8PC.",
            "A new phone",
            "studio-mac",
            "",
        ),
    }
}

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let items = if demo.state == "queue" {
        vec![case("approval-remote"), case("account"), case("git-error")]
    } else {
        vec![case(&demo.state)]
    };
    let slot: Rc<std::cell::RefCell<Option<gpui::Entity<GpuiNoticeModalWindow>>>> =
        Default::default();
    let host_slot = slot.clone();
    let host: NoticeModalHost = Rc::new(move |command, cx: &mut App| {
        eprintln!("{command:?}");
        let Some(view) = host_slot.borrow().clone() else {
            return;
        };
        view.update(cx, |view, cx| {
            let mut items = view.items().to_vec();
            items.remove(0);
            if items.is_empty() {
                cx.quit();
            } else {
                view.set_items(items, cx);
            }
        });
    });
    let palette = demo.palette;
    let copied = demo.state == "copied";
    // A headless snapshot keeps the first-frame height (the app fits the window on its first
    // prepaint), so it starts tall enough for the three-button prompt.
    let snapshot = std::env::var_os("GHOSTEX_NATIVE_MODAL_DEMO_SNAPSHOT").is_some();
    let (_, view) = super::open_modal_window(
        NOTICE_MODAL_WIDTH,
        if snapshot {
            260.0
        } else {
            NOTICE_MODAL_INITIAL_HEIGHT
        },
        move |window, cx| {
            cx.new(|cx| {
                let mut view = GpuiNoticeModalWindow::new(palette, host, items, window, cx);
                if copied {
                    view.mark_copied();
                }
                view
            })
        },
        cx,
    );
    *slot.borrow_mut() = Some(view);
}
