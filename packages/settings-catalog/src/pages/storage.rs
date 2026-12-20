use crate::data::{STORAGE_BUILD_OUTPUT_IDLE_DAYS_OPTIONS, STORAGE_WORKTREE_IDLE_DAYS_OPTIONS};
use crate::rows::{row, section, Page, Section};

/// Settings › Storage (id `storage`): the Storage extension's page, under Extensions. Install and
/// Uninstall of its disk scanner (the `storage` extension component), the cleanups gxserver runs by
/// itself, the low-space notice, and Clean up now.
///
/// CDXC:Storage 2026-12-16 DECISION:
/// User (Storage design page, approved): the scanner downloads only on Install and the page is
/// built in; "Every switch that deletes something is off until you turn it on. Each one says
/// exactly what it removes and when"; Clean up now "shows the list first, then asks". Q4 "One
/// setting, moved to Storage": the old General › Sidebar row "Clean up merged threads by
/// themselves" (`cleanUpMergedThreads`) is this page's Auto clean worktrees, same key and default,
/// so a saved value carries over. Q6 "Phone low-space notice only": the phone gets no Storage page.
/// SEE-ALSO: apps/desktop/src/app/window/settings_modal/tabs/storage.rs (the page),
/// apps/desktop/src/app/native_storage/ (the rail's Storage page), server/src/storage_extension
/// (the cleanup passes), packages/gx-protocol/src/storage_component.rs (the wire contract).
pub(crate) fn page() -> Page {
    Page {
        id: "storage",
        title: "Storage",
        sections: vec![install(), clean_up(), warn()],
    }
}

fn install() -> Section {
    section(
        "install",
        "Storage",
        vec![
            row("storageInstall", "Install Storage", "Downloads Storage's disk scanner for this computer (a few MB), then the Storage button shows on the rail: a map of what fills each of your computers' disks, and what Ghostex itself left behind. Uninstall removes the scanner and its cache; your settings here are kept."),
            row("storageCleanUpNow", "Clean up now", "Runs the cleanups switched on below right away. It lists what would go first, and removes nothing until you confirm."),
        ],
    )
}

fn clean_up() -> Section {
    section(
        "cleanUp",
        "Clean up by itself",
        vec![
            row("cleanUpMergedThreads", "Auto clean worktrees", "Removes a worktree Ghostex made once its branch is merged and it has nothing uncommitted or unpushed, or once no one has used it for the days below, after saving its unsaved work to a hidden git commit. Never one whose chat is running or waiting on you; the chat stays, asleep."),
            row("storageWorktreeIdleDays", "Unmerged worktrees go after", "How long a worktree Ghostex made that isn't merged stays unused before Auto clean worktrees removes it, its unsaved work saved first. Shown while Auto clean worktrees is on.").options(STORAGE_WORKTREE_IDLE_DAYS_OPTIONS),
            row("storageClearBuildOutput", "Clear build output in idle worktrees", "Deletes target, node_modules, dist, .next and build inside worktrees no one has opened for the days below. Your code and git history stay; the next build makes them again."),
            row("storageBuildOutputIdleDays", "Build output goes after", "How long a worktree stays unopened before its build output is cleared. Shown while Clear build output in idle worktrees is on.").options(STORAGE_BUILD_OUTPUT_IDLE_DAYS_OPTIONS),
            row("storageRemoveTestCopies", "Remove leftover test copies", "Test servers agents left behind, 7 days after their last use, and older versions of what Ghostex downloads for Collab, Easy Connect and Storage once the newer one is installed."),
            row("storageClearAgentTemp", "Clear agent temp folders", "Temp folders of chats that ended more than 7 days ago. Never a folder of a chat that is still open."),
        ],
    )
}

fn warn() -> Section {
    section(
        "warn",
        "Warn",
        vec![row(
            "storageLowSpaceWarning",
            "Warn when a computer is low on space",
            "Under 20 GB free, a notice names the computer; clicking it starts an agent that frees up space.",
        )],
    )
}
