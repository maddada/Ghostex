//! What the downgrade window says about the engine's versions, progress and errors
//! (go_back/downgrade.rs), and about a report that didn't go out.

use crate::app::window::downgrade_modal::*;
use crate::downgrade_report::NotSent;
use crate::go_back::downgrade::*;
use ghostex_i18n::{tr, tr_args};

/// A version of the engine's list as the window shows it.
pub(super) fn version_row(entry: &DowngradeVersion) -> VersionRow {
    use DataCompatibility::Incompatible;
    use DowngradeInstallMethod::{ManualDownload, Unavailable};
    let blocked = match (&entry.compatibility, &entry.install_method) {
        (Incompatible(IncompatibleReason::StartsMovedChatsTwice), _) => {
            Some(tr("Not possible: could start a moved chat twice"))
        }
        (Incompatible(IncompatibleReason::CannotReadData), _) => {
            Some(tr("Not possible: can't read your newer data"))
        }
        (_, Unavailable(UnavailableReason::NoInternet)) => Some(tr("Needs internet")),
        (_, Unavailable(_)) => Some(tr("Not made for this computer")),
        _ if !entry.fits_on_disk => Some(tr("Not enough free space")),
        _ => None,
    };
    let note = match blocked {
        Some(why) => why.to_string(),
        None => {
            let before = entry.is_previous.then(|| tr("The one before").to_string());
            let place = match entry.download_bytes {
                _ if entry.is_kept_local => Some(tr("On this computer").to_string()),
                Some(bytes) if bytes > 0 => Some(megabytes(bytes)),
                _ => None,
            };
            let parts: Vec<String> = before.into_iter().chain(place).collect();
            parts.join(" · ")
        }
    };
    VersionRow {
        version: entry.version.clone(),
        note,
        usable: blocked.is_none(),
        opens_page: matches!(entry.install_method, ManualDownload { .. }),
        native_chats_sleep: entry.native_chats_sleep,
        mixes_accounts: mixes_accounts(&entry.version),
    }
}

fn megabytes(bytes: u64) -> String {
    format!("{} MB", bytes.div_ceil(1_000_000))
}

/// The three lines of a downgrade under way at `stage`: the older version comes first and the data
/// is copied right before the switch, so the copy is fresh and a broken download copies nothing.
pub(super) fn going(to: &str, stage: &DowngradeStage, kept_here: bool) -> DowngradeStep {
    use StepState::{Done, Later, Now};
    let version = [("version", to)];
    let (fetch, copy, restart) = match stage {
        DowngradeStage::PreparingInstall | DowngradeStage::ReadyToQuit => (Done, Done, Now),
        DowngradeStage::DataCopied { .. } => (Done, Done, Later),
        DowngradeStage::BackingUpData => (Done, Now, Later),
        _ if kept_here => (Done, Now, Later),
        _ => (Now, Later, Later),
    };
    let mut part = None;
    let fetch_text = match stage {
        _ if kept_here => tr_args("{version} is still on this computer", &version),
        _ if fetch == Done => tr_args("{version} downloaded and checked", &version),
        DowngradeStage::Verifying => tr_args("Checking {version}…", &version),
        DowngradeStage::Downloading {
            received_bytes,
            total_bytes: Some(total),
            ..
        } if *total > 0 => {
            part = Some(*received_bytes as f32 / *total as f32);
            tr_args(
                "Downloading {version} · {done} of {total}",
                &[
                    ("version", to),
                    ("done", &(received_bytes / 1_000_000).to_string()),
                    ("total", &megabytes(*total)),
                ],
            )
        }
        _ => tr_args("Downloading {version}…", &version),
    };
    let copy_text = match copy {
        Done => tr("Your data is copied"),
        _ => tr("Copying your data…"),
    };
    let line = |state, text: String, part| ProgressLine { state, text, part };
    DowngradeStep::Going {
        to: to.to_string(),
        lines: vec![
            line(fetch, fetch_text, part),
            line(copy, copy_text.to_string(), None),
            line(restart, tr("Restarting…").to_string(), None),
        ],
        can_cancel: !matches!(
            stage,
            DowngradeStage::PreparingInstall | DowngradeStage::ReadyToQuit
        ),
    }
}

pub(super) fn failed(to: &str, error: &DowngradeError) -> DowngradeStep {
    DowngradeStep::Failed {
        to: to.to_string(),
        why: in_words(error),
        again: !matches!(
            error,
            DowngradeError::NotReleaseInstall
                | DowngradeError::AlreadyInProgress
                | DowngradeError::PermissionDenied { .. }
        ),
    }
}

/// An engine error as the user reads it; its details are in the log.
pub(super) fn in_words(error: &DowngradeError) -> String {
    let text = match error {
        DowngradeError::DiskFull {
            required_bytes,
            available_bytes,
            ..
        } => {
            return tr_args(
                "It needs {needed} of free space, and there is {free}.",
                &[
                    ("needed", &megabytes(*required_bytes)),
                    ("free", &megabytes(*available_bytes)),
                ],
            );
        }
        DowngradeError::NotReleaseInstall => tr("This Ghostex was built on this computer."),
        DowngradeError::AlreadyInProgress => tr("Ghostex is already going back in another window."),
        DowngradeError::VersionNotAllowed { .. } | DowngradeError::ReleaseAssetMissing { .. } => {
            tr("That version can't be downloaded any more.")
        }
        DowngradeError::DataIncompatible { .. } => tr("That version can't read your newer data."),
        DowngradeError::NoInternet => tr("There is no internet connection."),
        DowngradeError::BackupFailed { .. } => tr("Your data couldn't be copied first."),
        DowngradeError::DownloadInterrupted { .. } => tr("The download broke off."),
        DowngradeError::VerificationFailed { .. } => {
            tr("The download isn't the one we released, so it wasn't used.")
        }
        DowngradeError::PermissionDenied { .. } => {
            tr("Ghostex may not replace itself where it is installed.")
        }
        DowngradeError::SwapLaunchFailed { .. } => {
            tr("The older version couldn't be put in place.")
        }
        DowngradeError::SwapRollback { .. } => tr("The older version didn't start."),
        DowngradeError::Cancelled => tr("It was cancelled."),
    };
    text.to_string()
}

/// The step for a report that didn't go out, or may not have.
pub(super) fn not_sent(why: &NotSent, kept: bool) -> DowngradeStep {
    let words = match why {
        NotSent::NoConnection(_) | NotSent::NotNow(_) if !kept => tr(
            "It couldn't be kept on this computer either. You can send it again, or go on without it.",
        ),
        NotSent::Unsure(_) => {
            tr("No answer came back. You can send it again, or go on without it.")
        }
        NotSent::NoConnection(_) => tr(
            "There is no connection to our server. Your report is kept, and Ghostex sends it later by itself.",
        ),
        NotSent::NotNow(_) => tr(
            "Our server can't take it right now. Your report is kept, and Ghostex sends it later by itself.",
        ),
        NotSent::Refused(_) => tr(
            "Our server didn't accept it. You can change it and send it again, or go on without it.",
        ),
        NotSent::TestCopy => tr("This is a test copy of Ghostex, which sends nothing."),
    };
    DowngradeStep::NotSent {
        why: words.to_string(),
        refused: matches!(why, NotSent::Refused(_)),
        unsure: matches!(why, NotSent::Unsure(_)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(version: &str) -> DowngradeVersion {
        DowngradeVersion {
            version: version.to_string(),
            released_at: None,
            is_kept_local: false,
            is_previous: false,
            download_bytes: Some(311_400_000),
            required_free_bytes: None,
            fits_on_disk: true,
            compatibility: DataCompatibility::Compatible,
            install_method: DowngradeInstallMethod::DownloadAndSwap,
            native_chats_sleep: native_chats_sleep_for(version),
        }
    }

    #[test]
    fn a_row_says_what_it_costs_or_why_it_cannot_be_picked() {
        let before = DowngradeVersion {
            is_previous: true,
            ..entry("15.1.0")
        };
        assert_eq!(version_row(&before).note, "The one before · 312 MB");
        assert_eq!(version_row(&entry("15.0.2")).note, "312 MB");
        let old = DowngradeVersion {
            compatibility: DataCompatibility::Incompatible(
                IncompatibleReason::StartsMovedChatsTwice,
            ),
            ..entry("14.2.0")
        };
        assert!(!version_row(&old).usable);
        let full = DowngradeVersion {
            fits_on_disk: false,
            ..entry("15.0.1")
        };
        assert!(!version_row(&full).usable);
        assert_eq!(version_row(&full).usable, full.is_usable());
    }

    #[test]
    fn the_lines_follow_the_engine_step_by_step() {
        let states = |stage, kept_here| match going("15.1.0", &stage, kept_here) {
            DowngradeStep::Going { lines, .. } => {
                lines.into_iter().map(|line| line.state).collect::<Vec<_>>()
            }
            _ => unreachable!(),
        };
        use StepState::{Done, Later, Now};
        assert_eq!(
            states(DowngradeStage::CheckingSpace, false),
            [Now, Later, Later]
        );
        assert_eq!(
            states(DowngradeStage::Verifying, false),
            [Now, Later, Later]
        );
        assert_eq!(
            states(DowngradeStage::BackingUpData, false),
            [Done, Now, Later]
        );
        assert_eq!(
            states(DowngradeStage::DataCopied { damaged: true }, false),
            [Done, Done, Later]
        );
        assert_eq!(
            states(DowngradeStage::PreparingInstall, false),
            [Done, Done, Now]
        );
        assert_eq!(
            states(DowngradeStage::CheckingSpace, true),
            [Done, Now, Later]
        );
        assert_eq!(states(DowngradeStage::ReadyToQuit, true), [Done, Done, Now]);
    }

    #[test]
    fn it_can_be_cancelled_until_the_older_version_is_put_in_place() {
        let can_cancel = |stage| match going("15.1.0", &stage, false) {
            DowngradeStep::Going { can_cancel, .. } => can_cancel,
            _ => unreachable!(),
        };
        assert!(can_cancel(DowngradeStage::BackingUpData));
        assert!(can_cancel(DowngradeStage::Verifying));
        assert!(can_cancel(DowngradeStage::DataCopied { damaged: true }));
        assert!(!can_cancel(DowngradeStage::PreparingInstall));
        assert!(!can_cancel(DowngradeStage::ReadyToQuit));
    }
}
