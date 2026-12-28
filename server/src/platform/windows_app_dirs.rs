//! Where the installed app is on Windows, for a gxserver or `ghostex` that runs from its managed
//! copy under Ghostex's data folder. That copy holds only the programs
//! (apps/desktop/src/windows_terminal_backend/native_package.rs).

use std::path::PathBuf;

/// The folder the app last recorded, then the per-user install (the order
/// `code_server_prompt_editor_command` in ghostex_cli/editors/prompt.rs uses). Neither has to exist.
pub(crate) fn windows_app_dirs() -> Vec<PathBuf> {
    let recorded =
        std::fs::read_to_string(crate::ghostex_cli::rpc::storage_paths().windows_app_dir_file())
            .ok()
            .map(|dir| dir.trim().to_string())
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from);
    let per_user = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|root| root.join("Ghostex").join("current"));
    [recorded, per_user].into_iter().flatten().collect()
}
