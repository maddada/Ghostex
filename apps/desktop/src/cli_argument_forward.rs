//! A `ghostex <verb>` that reached the macOS app's own executable runs the bundled CLI instead.
//!
//! CDXC:Cli 2026-12-16 WHY:
//! On 2026-12-15 an agent on a Mac ran `G=$(ls /Applications/Ghostex.app/Contents/MacOS/ghostex …/Resources/*/ghostex | head -1); $G computers`. A Mac's disk ignores letter case, so `Contents/MacOS/ghostex` is the app's executable `Ghostex`, and `ghostex computers` started a second Ghostex app. It opened its own Easy Connect client to every connected computer with the app's keys beside the real app's, so the link to the Windows PC dropped every ~16 s (~208 drops an hour, a `computers.grant` in the PC's security log each time) for a day, until gxserver restarted. LaunchServices never passes a bare word to the app (links and files arrive as Apple events, its own options start with `-`), so a first argument that reads like a CLI verb was typed at the app by mistake: it now runs `Contents/Resources/CLI/ghostex` with the same arguments, which is what the caller meant, and never starts the app. Windows and Linux already hand a second launch to the running app (windows_single_instance.rs, session_link_handoff.rs).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Runs the bundled CLI in place of this process when the arguments are a CLI command; returns
/// only when they are not.
pub(crate) fn run_cli_instead_of_app() {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    if !reads_like_cli_command(&arguments) {
        return;
    }
    let cli = std::env::current_exe()
        .ok()
        .as_deref()
        .and_then(bundled_cli_path);
    let Some(cli) = cli else {
        eprintln!(
            "This is the Ghostex app, not the ghostex command line, and this copy has no bundled CLI at Contents/Resources/CLI/ghostex. Run `ghostex` from your PATH instead."
        );
        std::process::exit(2);
    };
    use std::os::unix::process::CommandExt as _;
    // `exec` only returns on failure; the CLI picks its mode from its own name (server/src/main.rs).
    let error = std::process::Command::new(&cli).args(&arguments).exec();
    eprintln!(
        "This is the Ghostex app, not the ghostex command line, and {} could not be run: {error}",
        cli.display()
    );
    std::process::exit(2);
}

/// A first argument that is a bare word (`computers`, `sessions`, `agents`): letters, digits and
/// `-`, not an option. Links, paths and the app's own `-`/`--` options are left to the app.
fn reads_like_cli_command(arguments: &[OsString]) -> bool {
    let Some(first) = arguments.first().and_then(|argument| argument.to_str()) else {
        return false;
    };
    !first.is_empty()
        && !first.starts_with('-')
        && first
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '-')
}

/// `<bundle>.app/Contents/Resources/CLI/ghostex` for an executable inside `<bundle>.app`.
fn bundled_cli_path(executable: &Path) -> Option<PathBuf> {
    let bundle = executable.ancestors().find(|ancestor| {
        ancestor
            .extension()
            .is_some_and(|extension| extension == "app")
    })?;
    let cli = bundle.join("Contents/Resources/CLI/ghostex");
    cli.is_file().then_some(cli)
}
