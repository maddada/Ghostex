//! Classifies a native file, folder or save dialog's answer into Picked, Cancelled or Unavailable,
//! and formats one plain user-facing line whenever the dialog could not open (a real cancel stays
//! silent).

use futures::channel::oneshot;

/// Outcome of `cx.prompt_for_paths` or `cx.prompt_for_new_path`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FileDialogOutcome<T> {
    /// The user picked one or more paths.
    Picked(T),
    /// The user cancelled the dialog: stay silent.
    Cancelled,
    /// The system could not open or finish the dialog; carries the raw error for logs and Details.
    Unavailable(String),
}

/// Which kind of system dialog failed to open, for plain titles and inline lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FileDialogKind {
    File,
    Folder,
    #[allow(dead_code)]
    Save,
}

impl FileDialogKind {
    pub(crate) const fn title(self) -> &'static str {
        match self {
            Self::File => "File window didn't open",
            Self::Folder => "Folder window didn't open",
            Self::Save => "Save window didn't open",
        }
    }

    pub(crate) const fn opening(self) -> &'static str {
        match self {
            Self::File => "Couldn't open the file window.",
            Self::Folder => "Couldn't open the folder window.",
            Self::Save => "Couldn't open the save window.",
        }
    }
}

/// Awaits a GPUI file or folder dialog oneshot without collapsing errors into cancel.
pub(crate) async fn await_file_dialog<T>(
    receiver: oneshot::Receiver<anyhow::Result<Option<T>>>,
) -> FileDialogOutcome<T> {
    classify_file_dialog_result(receiver.await)
}

pub(crate) fn classify_file_dialog_result<T>(
    result: Result<anyhow::Result<Option<T>>, oneshot::Canceled>,
) -> FileDialogOutcome<T> {
    match result {
        Ok(Ok(Some(picked))) => FileDialogOutcome::Picked(picked),
        Ok(Ok(None)) => FileDialogOutcome::Cancelled,
        Ok(Err(error)) => FileDialogOutcome::Unavailable(error.to_string()),
        Err(_) => {
            FileDialogOutcome::Unavailable("the file dialog closed before answering".to_string())
        }
    }
}

/// Records the raw failure reason in the support log.
pub(crate) fn log_file_dialog_unavailable(action: &str, reason: &str) {
    #[cfg(not(ghostex_web))]
    {
        eprintln!("[ghostex] file dialog unavailable ({action}): {reason}");
        crate::support_logs::append(
            crate::support_logs::GpuiSupportLog::AppModal,
            "gpui.fileDialog.unavailable",
            serde_json::json!({
                "action": action,
                "error": reason,
            }),
        );
    }
    #[cfg(ghostex_web)]
    {
        let _ = (action, reason);
    }
}

/// One plain line for inline error surfaces when a file, folder or save window could not open.
pub(crate) fn file_dialog_unavailable_line(kind: FileDialogKind, instead: Option<&str>) -> String {
    let prefix = kind.opening();
    match instead {
        Some(instead) => format!("{prefix} {instead}"),
        None => format!("{prefix} {}", file_dialog_unavailable_body(None)),
    }
}

/// Plain toast description paired with `FileDialogKind::title`.
pub(crate) fn file_dialog_unavailable_body(instead: Option<&str>) -> String {
    match instead {
        Some(instead) => instead.to_string(),
        None if cfg!(target_os = "linux") => {
            "Check that your desktop's file picker (xdg-desktop-portal) is installed and running."
                .to_string()
        }
        None => "Try again.".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classify_preserves_cancel_and_surfaces_errors() {
        assert_eq!(
            classify_file_dialog_result(Ok(Ok(Some(vec!["a.txt"])))),
            FileDialogOutcome::Picked(vec!["a.txt"])
        );
        assert_eq!(
            classify_file_dialog_result::<Vec<&str>>(Ok(Ok(None))),
            FileDialogOutcome::Cancelled
        );
        assert_eq!(
            classify_file_dialog_result::<Vec<&str>>(Ok(Err(anyhow::anyhow!(
                "missing xdg-desktop-portal"
            )))),
            FileDialogOutcome::Unavailable("missing xdg-desktop-portal".to_string())
        );
        let (tx, rx) = oneshot::channel::<anyhow::Result<Option<Vec<&str>>>>();
        drop(tx);
        assert!(matches!(
            futures::executor::block_on(await_file_dialog(rx)),
            FileDialogOutcome::Unavailable(_)
        ));
    }

    #[test]
    fn unavailable_line_includes_alternative_when_provided() {
        assert_eq!(
            file_dialog_unavailable_line(
                FileDialogKind::File,
                Some("Paste a picture or file instead."),
            ),
            "Couldn't open the file window. Paste a picture or file instead."
        );
        assert_eq!(
            file_dialog_unavailable_body(Some("Drag folders onto the chat box instead.")),
            "Drag folders onto the chat box instead."
        );
    }
}
