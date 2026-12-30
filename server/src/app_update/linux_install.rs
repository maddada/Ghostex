//! How this Linux computer's Ghostex was installed, and the command that updates it.
//!
//! CDXC:Updates 2026-11-18 DECISION:
//! User (Q83, "Show the command and a link", after "i really dont know how to update"; it replaced Autopilot's earlier Q81 pick "Update runs the right command"): on Linux the Ghostex card works out how Ghostex was installed and shows the command that updates it, in words ("To update, run this in a terminal:") with Copy command, and the release page link is always shown; Ghostex does not run the command itself (that it opens no terminal is superseded by Run in terminal, 2026-11-25 below). The titlebar's Linux update dialog shows the same line and command with Later, Release page and Copy command. gxserver answers it because it runs from the same package as the app (`/opt/ghostex/gxserver/bin`), so the package that owns the app next to it is the one to update, and every client (this desktop, another computer's Settings > Updates, the phone) reads the same answer in `/api/appUpdateStatus` (`linuxUpdate`). The AppImage keeps its own download and swap (linux_updater.rs); a tarball, or an install no package manager owns, gets the release page link only.
//!
//! CDXC:Updates 2026-11-25 DECISION:
//! User, after `yay -S --overwrite '/opt/ghostex/*' ghostex-bin` stopped at the clean-build menu, the diff menu and "Proceed with installation?" and then left the old app running: "make it not need these answers by adding something to the command" and "make the command quit ghostex and start it again after finishing install". The command now answers every prompt itself (yay `--noconfirm --answerclean All --answerdiff None --answeredit None`, paru `--noconfirm --skipreview`, pacman and makepkg `--noconfirm`, apt `-y`, dnf `-y`, zypper `--non-interactive`; only the sudo password is left) and ends with `&& <app>/gxserver/bin/ghostex app-update restart`, which quits a Ghostex that was running and opens it on the installed version (server/src/ghostex_cli/app_restart.rs). Ghostex still never runs it, because it needs the user's password. Run in terminal (user: "can we please create a terminal for them and have them just hit enter there? add button to do this please", in Main Hub) opens a Main Hub terminal with the command typed in (server/src/shown_commands/), and the line above the command says that instead of the earlier "Ghostex can't run it for you", which the user called wrong once the button existed ("the text saying ghostex can't run it for you is wrong"): it needs your password, Run in terminal types it in, you only press Enter, any agent can check it first. Where the button is missing (another computer on an older gxserver) the line only says it needs the password. This supersedes the 2026-11-18 command text (the plain install commands) and its line "To update, run this in a terminal:", not the rest of that decision.
//! SEE-ALSO: apps/desktop/src/app/os_integration/linux_update_command.rs (the dialog), apps/desktop/src/app/window/settings_modal/tabs/updates/card.rs, apps/desktop/src/linux_updater.rs, tooling/release-gpui/customer-downloads.mjs (the asset names).
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::{json, Value};

const RELEASE_TAG_URL: &str = "https://github.com/maddada/Ghostex/releases/tag/v";
const RELEASE_LATEST_URL: &str = "https://github.com/maddada/Ghostex/releases/latest";
const RELEASE_DOWNLOAD_URL: &str = "https://github.com/maddada/Ghostex/releases/download/v";
/// The AUR package Ghostex publishes (tooling/release-gpui/publish-aur.mjs).
const AUR_PACKAGE: &str = "ghostex-bin";
/// The AppImage launcher's stamp beside the copy it runs (tooling/packaging/appimage/AppRun).
const APPIMAGE_INSTALL_STAMP: &str = ".ghostex-appimage";
/// The stamp a Linux `cargo xtask start` writes into a package-owned app folder it installed over
/// (tooling/xtask/src/start/install.rs, `write_linux_dev_install_stamp`).
const DEV_INSTALL_STAMP: &str = ".ghostex-dev-install";

#[derive(Clone, Debug, PartialEq, Eq)]
enum InstallKind {
    /// Owned by a pacman package (the AUR's `ghostex-bin`). `overwrite` is the app folder when a
    /// development build is installed over the package's files.
    Pacman {
        package: String,
        overwrite: Option<PathBuf>,
    },
    Deb,
    Rpm,
    AppImage,
    /// The tarball, or files no package manager knows.
    Manual,
}

impl InstallKind {
    fn name(&self) -> &'static str {
        match self {
            Self::Pacman { .. } => "pacman",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
            Self::AppImage => "appimage",
            Self::Manual => "manual",
        }
    }
}

/// Worked out once: the package that owns the app does not change while this gxserver runs (an
/// update restarts it from the new build).
fn install_kind() -> &'static InstallKind {
    static KIND: OnceLock<InstallKind> = OnceLock::new();
    KIND.get_or_init(|| {
        std::env::current_exe()
            .ok()
            .map(|exe| detect(&exe))
            .unwrap_or(InstallKind::Manual)
    })
}

/// `<install>/gxserver/bin/gxserver` sits beside the app executable `<install>/Ghostex`.
fn detect(gxserver_exe: &Path) -> InstallKind {
    let install = gxserver_exe
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent);
    if install.is_some_and(|install| install.join(APPIMAGE_INSTALL_STAMP).is_file()) {
        return InstallKind::AppImage;
    }
    let app = install
        .map(|install| install.join("Ghostex"))
        .filter(|app| app.is_file())
        .unwrap_or_else(|| gxserver_exe.to_path_buf());
    let owner = |program: &str, args: &[&str]| -> Option<String> {
        on_path(program)?;
        let output = Command::new(program).args(args).arg(&app).output().ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).trim().to_string())
            .filter(|text| !text.is_empty())
    };
    if let Some(package) = owner("pacman", &["-Qqo"]) {
        return InstallKind::Pacman {
            package: package.lines().next().unwrap_or(&package).to_string(),
            overwrite: install
                .filter(|install| is_dev_install(install))
                .map(Path::to_path_buf),
        };
    }
    if owner("dpkg", &["-S"]).is_some() {
        return InstallKind::Deb;
    }
    if owner("rpm", &["-qf"]).is_some() {
        return InstallKind::Rpm;
    }
    InstallKind::Manual
}

/// Whether the app folder holds a development build installed over the package's files.
///
/// CDXC:Updates 2026-11-23 WHY: a Linux `cargo xtask start` mirrors its own build over the package's /opt/ghostex, which leaves files no package owns (new hashed page chunks, the bundled skill folder, the CEF runtime), and pacman refuses the next upgrade when the new package contains any of them ("exists in filesystem"; the user had to rerun it with `--overwrite`). The start stamps the gxserver build it installed; the stamp is only believed while that build is still the one installed, so after a real package upgrade replaces it (the unowned stamp itself stays behind) the command is the plain one again. Release installs never carry the stamp.
fn is_dev_install(install: &Path) -> bool {
    let read_identity = |path: PathBuf| -> Option<String> {
        let value: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        Some(value["buildIdentity"].as_str()?.to_string()).filter(|text| !text.is_empty())
    };
    let stamped = read_identity(install.join(DEV_INSTALL_STAMP));
    stamped.is_some()
        && stamped == read_identity(install.join("gxserver").join("build-identity.json"))
}

/// The first `program` on the PATH a terminal would have.
fn on_path(program: &str) -> Option<PathBuf> {
    let path = crate::managed_tools::run::job_path(&[]);
    let directories: Vec<PathBuf> = std::env::split_paths(&path).collect();
    crate::platform::live_path::find_in(program, &directories)
}

fn first_on_path<'a>(programs: &[&'a str]) -> Option<&'a str> {
    programs
        .iter()
        .copied()
        .find(|program| on_path(program).is_some())
}

/// The release asset's processor name, as the release names it (`deb`, else `rpm`).
fn asset_arch(deb: bool) -> Option<&'static str> {
    match (std::env::consts::ARCH, deb) {
        ("x86_64", true) => Some("amd64"),
        ("aarch64", true) => Some("arm64"),
        ("x86_64", false) => Some("x86_64"),
        ("aarch64", false) => Some("aarch64"),
        _ => None,
    }
}

/// `cd` into a fresh folder, download `file` from the release, then hand it to `install`.
fn download_then(version: &str, file: &str, install: &str) -> Option<String> {
    let url = format!("{RELEASE_DOWNLOAD_URL}{version}/{file}");
    let download = match first_on_path(&["curl", "wget"])? {
        "curl" => format!("curl -fLO {url}"),
        _ => format!("wget {url}"),
    };
    Some(format!(
        "cd \"$(mktemp -d)\" && {download} && {install} ./{file}"
    ))
}

/// A plain stable version only (`11.9.0`): it goes into a command.
fn safe_version(version: &str) -> Option<&str> {
    let parts: Vec<&str> = version.split('.').collect();
    (parts.len() == 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())))
    .then_some(version)
}

/// The command that updates Ghostex installed as `kind` to `version` without asking anything but
/// the sudo password, then opens the installed version when Ghostex was running (`restart`), or
/// `None` when only the release page can (the AppImage updates itself; a tarball has no package
/// manager).
fn update_command(kind: &InstallKind, version: Option<&str>, restart: &str) -> Option<String> {
    let install = install_command(kind, version)?;
    Some(format!("{install} && {restart}"))
}

fn install_command(kind: &InstallKind, version: Option<&str>) -> Option<String> {
    match kind {
        InstallKind::Pacman { package, overwrite } => {
            if !package
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@".contains(&byte))
            {
                return None;
            }
            let overwrite = match overwrite {
                Some(install) => {
                    let install = install.to_str()?;
                    if !install
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@/".contains(&byte))
                    {
                        return None;
                    }
                    format!(" --overwrite '{install}/*'")
                }
                None => String::new(),
            };
            match first_on_path(&["yay", "paru"]) {
                Some("yay") => Some(format!(
                    "yay -S --noconfirm --answerclean All --answerdiff None --answeredit None{overwrite} {package}"
                )),
                Some(helper) => Some(format!(
                    "{helper} -S --noconfirm --skipreview{overwrite} {package}"
                )),
                None if package == AUR_PACKAGE && overwrite.is_empty() => Some(format!(
                    "cd \"$(mktemp -d)\" && git clone https://aur.archlinux.org/{AUR_PACKAGE}.git && cd {AUR_PACKAGE} && makepkg -si --noconfirm"
                )),
                // makepkg -i cannot pass --overwrite on to pacman, so the built package is installed by hand.
                None if package == AUR_PACKAGE => Some(format!(
                    "cd \"$(mktemp -d)\" && git clone https://aur.archlinux.org/{AUR_PACKAGE}.git && cd {AUR_PACKAGE} && makepkg -s --noconfirm && sudo pacman -U --noconfirm{overwrite} ./{AUR_PACKAGE}-*.pkg.tar.zst"
                )),
                None => Some(format!("sudo pacman -S --noconfirm{overwrite} {package}")),
            }
        }
        InstallKind::Deb => {
            let version = safe_version(version?)?;
            let file = format!("ghostex_{version}_{}.deb", asset_arch(true)?);
            download_then(version, &file, "sudo apt install -y")
        }
        InstallKind::Rpm => {
            let version = safe_version(version?)?;
            let file = format!("ghostex-{version}-1.{}.rpm", asset_arch(false)?);
            // Release rpms are not GPG signed; zypper refuses those unless told.
            let install = match first_on_path(&["dnf", "zypper"])? {
                "dnf" => "sudo dnf install -y",
                _ => "sudo zypper --non-interactive install --allow-unsigned-rpm",
            };
            download_then(version, &file, install)
        }
        InstallKind::AppImage | InstallKind::Manual => None,
    }
}

/// The `ghostex` CLI beside this gxserver (`<app>/gxserver/bin/ghostex`, the file the package's
/// `/usr/bin/ghostex` wrapper runs), so the restart runs the CLI the install just put there even
/// when another `ghostex` comes first on the terminal's PATH.
fn restart_command() -> String {
    let cli = std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("ghostex")))
        .filter(|cli| cli.is_file())
        .and_then(|cli| cli.to_str().map(str::to_string))
        .filter(|cli| {
            cli.bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@/".contains(&byte))
        })
        .unwrap_or_else(|| "ghostex".to_string());
    format!("{cli} app-update restart")
}

fn release_url(version: Option<&str>) -> String {
    match version.and_then(safe_version) {
        Some(version) => format!("{RELEASE_TAG_URL}{version}"),
        None => RELEASE_LATEST_URL.to_string(),
    }
}

/// `{ kind, command, releaseUrl }` for a Linux app, `null` elsewhere. Only an available version
/// gets a command: there is nothing to run without one.
pub(super) fn linux_update(app_platform: Option<&str>, available_version: Option<&str>) -> Value {
    if !cfg!(target_os = "linux") || app_platform != Some("linux") {
        return Value::Null;
    }
    let kind = install_kind();
    let restart = restart_command();
    let command =
        available_version.and_then(|version| update_command(kind, Some(version), &restart));
    // An older gxserver sends no `runInTerminal`, so clients show Run in terminal only with it.
    let run_in_terminal = command
        .is_some()
        .then_some(crate::shown_commands::LINUX_UPDATE);
    json!({
        "kind": kind.name(),
        "command": command,
        "runInTerminal": run_in_terminal,
        "releaseUrl": release_url(available_version),
    })
}

/// The update command this computer shows now (`linuxUpdate.command`), for Run in terminal
/// (server/src/shown_commands/registry.rs): `None` without one to show.
pub(crate) async fn shown_update_command(state: &crate::server::AppState) -> Option<String> {
    let answer = super::status::ask_app(state, "status").await;
    super::status::compose_status(state, &answer)["linuxUpdate"]["command"]
        .as_str()
        .map(str::to_string)
}

/// The command Settings > Updates' Go back row, What's New > Downgrade and the Go back dialog
/// show for going back to `version` over a deb, rpm or cached Arch pacman install, for Run in
/// terminal (server/src/shown_commands/): matches `downgrade_linux.rs` on the desktop. `None` for
/// any other install, or a version that isn't a plain release.
pub(crate) fn go_back_command(version: &str) -> Option<String> {
    let version = safe_version(version.trim_start_matches('v'))?;
    let restart = restart_command();
    match install_kind() {
        InstallKind::Deb | InstallKind::Rpm => {
            go_back_package_command(version, std::env::consts::ARCH, Path::new("/"), &restart)
        }
        InstallKind::Pacman { package, .. } => {
            go_back_pacman_command(package, version, Path::new("/"), &restart)
        }
        InstallKind::AppImage | InstallKind::Manual => None,
    }
}

fn go_back_pacman_command(
    package: &str,
    version: &str,
    root: &Path,
    restart: &str,
) -> Option<String> {
    if !package
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@".contains(&byte))
    {
        return None;
    }
    let cache = root.join("var/cache/pacman/pkg");
    let prefix = format!("{package}-{version}-");
    let cached = std::fs::read_dir(cache)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .find(|path| {
            path.is_file()
                && path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| {
                        name.starts_with(&prefix)
                            && name.contains(".pkg.tar.")
                            && !name.ends_with(".sig")
                    })
        })?;
    let cached_str = cached.to_str()?;
    if !cached_str
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.+@/".contains(&byte))
    {
        return None;
    }
    Some(format!(
        "sudo pacman -U --noconfirm {cached_str} && {restart}"
    ))
}

fn go_back_package_command(
    version: &str,
    arch: &str,
    root: &Path,
    restart: &str,
) -> Option<String> {
    if root.join("var/lib/dpkg/info/ghostex.list").is_file() {
        let arch = match arch {
            "x86_64" => "amd64",
            "aarch64" => "arm64",
            _ => return None,
        };
        let file = format!("ghostex_{version}_{arch}.deb");
        let cmd = download_then(version, &file, "sudo apt install --allow-downgrades -y")?;
        return Some(format!("{cmd} && {restart}"));
    }
    if !matches!(arch, "x86_64" | "aarch64") {
        return None;
    }
    let file = format!("ghostex-{version}-1.{arch}.rpm");
    if root.join("usr/bin/dnf").exists() {
        let cmd = download_then(version, &file, "sudo dnf downgrade -y")?;
        return Some(format!("{cmd} && {restart}"));
    }
    if root.join("usr/bin/zypper").exists() {
        let cmd = download_then(
            version,
            &file,
            "sudo zypper --non-interactive install --oldpackage --allow-unsigned-rpm",
        )?;
        return Some(format!("{cmd} && {restart}"));
    }
    None
}

/// Why the app can't update itself, in words every client shows as they are (phones and desktops
/// from before `linuxUpdate` read only this): the command, or where to download.
pub(super) fn unsupported_reason(
    linux_update: &Value,
    available_version: Option<&str>,
) -> Option<String> {
    available_version?;
    if let Some(command) = linux_update["command"].as_str() {
        return Some(format!(
            "It needs your password. Run in terminal on Ghostex's update card types it into a terminal for you, or run it yourself: {command}"
        ));
    }
    match linux_update["kind"].as_str()? {
        "appimage" => Some("Use the update button in Ghostex's window there.".to_string()),
        _ => Some("Download the new version from github.com/maddada/Ghostex/releases.".to_string()),
    }
}
