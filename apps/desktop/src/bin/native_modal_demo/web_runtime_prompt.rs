//! Preview host for the web runtime prompt dialog an extension modal opens while the optional web
//! runtime is not installed. States: the default install prompt, `installing`, `failed`, and the
//! notices of app/helpers/web_runtime.rs and cef/shell/lifecycle.rs: `download-failed` and
//! `download-offline` (a failed download, with Try again), `offline`, `in-use`,
//! `wrong-runtime` (the downloaded one), `stray-runtime` (a copy outside it), `missing-files` and
//! `missing-files-details` (its Details open).
use super::web_runtime_prompt_modal::*;
use gpui::{App, AppContext as _};
use std::rc::Rc;

pub(super) fn open(demo: &super::DemoEnv, cx: &mut App) {
    let content = match demo.state.as_str() {
        "installing" => WebRuntimePromptModalContent {
            title: "Installing web runtime".to_string(),
            message: "Downloading the component…".to_string(),
            retry: None,
            details_shown: None,
            try_again: None,
        },
        "failed" => WebRuntimePromptModalContent {
            title: "The web runtime needs another try".to_string(),
            message: "Could not download cef-148.0.5+g1a2b3c4+chromium-148.0.7778.97-windows-x64.tar.gz: connection reset.".to_string(),
            retry: Some(true),
            details_shown: None,
            try_again: None,
        },
        "offline" => WebRuntimePromptModalContent {
            title: "The web runtime needs another try".to_string(),
            message: "Ghostex could not reach the download for the web runtime. Check the internet connection, then press Retry.".to_string(),
            retry: Some(true),
            details_shown: None,
            try_again: None,
        },
        "in-use" => WebRuntimePromptModalContent {
            title: "The web runtime needs another try".to_string(),
            message: "Windows is still using the web runtime's files, so they could not be replaced. Restart Ghostex, then press Retry.".to_string(),
            retry: Some(true),
            details_shown: None,
            try_again: None,
        },
        "download-failed" | "download-offline" => WebRuntimePromptModalContent {
            title: "Couldn't download the browser component".to_string(),
            message: if demo.state == "download-offline" {
                "You're offline. Ghostex tries again when you're back online."
            } else {
                "Ghostex tries again by itself in a few minutes."
            }
            .to_string(),
            retry: None,
            details_shown: None,
            try_again: Some("Try again"),
        },
        "wrong-runtime" => WebRuntimePromptModalContent {
            title: "Browser features unavailable".to_string(),
            message: "The Chromium runtime Ghostex downloaded is not CEF 158.0.6+g23f1736+chromium-158.0.8127.89, the one this version of Ghostex needs. Reinstall it in Settings > Browser, then restart Ghostex.".to_string(),
            retry: None,
            details_shown: None,
            try_again: None,
        },
        "stray-runtime" => WebRuntimePromptModalContent {
            title: "Browser features unavailable".to_string(),
            message: "Ghostex loaded the Chromium runtime at /opt/ghostex/libcef.so, which is CEF 156.0.31+ge603d97+chromium-156.0.8078.100, but this version of Ghostex needs CEF 158.0.6+g23f1736+chromium-158.0.8127.89. Remove that old copy, then restart Ghostex.".to_string(),
            retry: None,
            details_shown: None,
            try_again: None,
        },
        "missing-files" | "missing-files-details" => {
            let shown = demo.state == "missing-files-details";
            let notice = "Some of the web runtime's files are missing or damaged. Press Retry to download a clean copy.";
            let details = "The verified CEF component is missing its runtime library at C:\\Users\\sam\\AppData\\Local\\GhostexData\\components\\cef\\158.0.6-g23f1736-chromium-158.0.8127.89\\windows-x64\\libcef.dll.";
            WebRuntimePromptModalContent {
                title: "The web runtime needs another try".to_string(),
                message: if shown {
                    format!("{notice}\n\n{details}")
                } else {
                    notice.to_string()
                },
                retry: Some(true),
                details_shown: Some(shown),
                try_again: None,
            }
        }
        _ => WebRuntimePromptModalContent {
            title: "Web runtime not installed".to_string(),
            message: "Linear Board needs the web runtime, a ~142 MB optional install (one-time).\nWould you like to install it?".to_string(),
            retry: Some(false),
            details_shown: None,
            try_again: None,
        },
    };
    let host: WebRuntimePromptModalHost = Rc::new(|command, cx: &mut App| match command {
        WebRuntimePromptModalCommand::Install => eprintln!("install"),
        WebRuntimePromptModalCommand::Retry => eprintln!("retry"),
        WebRuntimePromptModalCommand::TryDownloadAgain => eprintln!("try again"),
        WebRuntimePromptModalCommand::ToggleDetails => eprintln!("details"),
        WebRuntimePromptModalCommand::Dismiss => {
            eprintln!("dismiss");
            cx.quit();
        }
    });
    let palette = demo.palette;
    super::open_modal_window(
        WEB_RUNTIME_PROMPT_MODAL_WIDTH,
        WEB_RUNTIME_PROMPT_MODAL_INITIAL_HEIGHT,
        move |window, cx| {
            cx.new(|cx| GpuiWebRuntimePromptModalWindow::new(content, palette, host, window, cx))
        },
        cx,
    );
}
