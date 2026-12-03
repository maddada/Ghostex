//! pacman (Arch Linux and its derivatives, Omarchy among them).
//!
//! CDXC:Updates 2026-12-03 WHY: Ghostex never runs `pacman -Sy` as root, which would refresh the
//! system's package lists without upgrading the rest (a partial upgrade, which Arch doesn't
//! support). The newest versions come from a private copy of the lists the way `checkupdates`
//! reads them (`fakeroot pacman -Sy --dbpath <copy>`, the installed packages linked in), and the
//! root step installs that one file from its repository's own server (`pacman -U <url>`), only
//! when pacman resolves it to that package alone, so nothing else it needs has to change; anything
//! else is "Needs a full system update first". A `file://` package or a local file is never used:
//! pacman checks those with LocalFileSigLevel (signatures optional by default), a download with
//! RemoteFileSigLevel, which must require one.
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::plan::{plain, web_address, Manager, Plan};
use super::programs::{query, query_text, query_within, Program};

/// How long a refresh of the private lists is used before the next read refreshes it again.
const LISTS_FRESH_FOR: Duration = Duration::from_secs(15 * 60);
/// How long a refresh may download.
const REFRESH_TIMEOUT: Duration = Duration::from_secs(120);

/// When the private lists were last refreshed (or tried), and why the try failed.
static REFRESHED: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);

pub(super) fn plan(package: &str) -> Plan {
    let mut plan = Plan::new(Manager::Pacman, package, String::new());
    if let Err(reason) = read(&mut plan, package) {
        plan.candidate = None;
        plan.refusal = Some(format!(
            "Ghostex couldn't ask pacman about {package}: {reason}."
        ));
    }
    plan
}

fn read(plan: &mut Plan, package: &str) -> Result<(), String> {
    let installed = query_text(Program::Pacman, &["-Q", "--", package])?;
    let installed = installed
        .split_whitespace()
        .nth(1)
        .filter(|version| version_text(version))
        .ok_or("its installed version can't be read")?;
    plan.installed = Some(installed.to_string());
    plan.homepage = query_text(Program::Pacman, &["-Qi", "--", package])
        .ok()
        .and_then(|info| {
            info.lines().find_map(|line| {
                let (key, value) = line.split_once(':')?;
                (key.trim() == "URL").then(|| web_address(value)).flatten()
            })
        });
    let lists = lists()?;
    let lists_text = lists.to_string_lossy().into_owned();
    let answer = query(
        Program::Pacman,
        &[
            "-Sp",
            "--dbpath",
            &lists_text,
            "--noconfirm",
            "--print-format",
            "%n\t%v\t%r\t%f",
            "--",
            package,
        ],
    )?;
    if !answer.ok() {
        let error = answer.stderr.to_lowercase();
        plan.refusal = Some(if error.contains("target not found") {
            format!(
                "{package} isn't in any repository this computer uses (an AUR package?), so Ghostex can't tell if it has an update. Update it the way you installed it."
            )
        } else {
            format!(
                "{package}'s update needs newer system packages. Run a full system update (sudo pacman -Syu) in a terminal first."
            )
        });
        return Ok(());
    }
    let targets: Vec<[&str; 4]> = answer
        .stdout
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            <[&str; 4]>::try_from(fields).ok()
        })
        .collect();
    let Some([_, version, repository, file]) =
        targets.iter().find(|[name, ..]| *name == package).copied()
    else {
        return Err("pacman named no package for it".to_string());
    };
    if !version_text(version) || !plain(repository, 64, b"._-") {
        return Err("pacman's answer can't be read".to_string());
    }
    if query_text(Program::Vercmp, &[version, installed])?.trim() != "1" {
        // Up to date (or newer than the repository).
        return Ok(());
    }
    plan.candidate = Some(version.to_string());
    plan.repository = Some(repository.to_string());
    let refusal = if targets.len() > 1 {
        Some(format!(
            "{package} {version} needs newer system packages. Run a full system update (sudo pacman -Syu) in a terminal first."
        ))
    } else if ignored(package) {
        Some(format!(
            "pacman is set to leave {package} alone (IgnorePkg in /etc/pacman.conf), so Ghostex doesn't update it."
        ))
    } else if !signatures_required()? {
        Some("pacman is set to install downloaded packages without checking their signatures, so Ghostex won't install them for you.".to_string())
    } else {
        None
    };
    if refusal.is_some() {
        plan.refusal = refusal;
        return Ok(());
    }
    let expected = format!("{package}-{version}-");
    if !file.starts_with(&expected) || !package_file(file) {
        return Err("pacman named an unexpected file".to_string());
    }
    let server = server(repository)?;
    let url = format!("{}/{file}", server.trim_end_matches('/'));
    plan.command = format!("sudo pacman -U --noconfirm {url}");
    plan.target = Some(url);
    Ok(())
}

/// A pacman version (`1:2.4.4-1`).
fn version_text(text: &str) -> bool {
    plain(text, 100, b"._+:~-")
}

/// A package file name (`claude-code-2.1.335-1-x86_64.pkg.tar.zst`).
fn package_file(file: &str) -> bool {
    plain(file, 255, b"@._+:-")
        && file.split_once(".pkg.tar").is_some_and(|(_, rest)| {
            rest.is_empty() || plain(rest, 8, b".") && rest.starts_with('.')
        })
}

/// The private copy of the package lists, refreshed when it is older than [`LISTS_FRESH_FOR`];
/// the system's own lists where `fakeroot` (which the refresh needs) isn't installed.
///
/// CDXC:Updates 2026-12-03 WHY: without `fakeroot` pacman refuses `-Sy` to a non-root user, and the
/// system's own lists are still a true (if older) answer: they were what `pacman -Syu` last read.
fn lists() -> Result<PathBuf, String> {
    let system = PathBuf::from(
        query_text(Program::PacmanConf, &["DBPath"])?
            .lines()
            .next()
            .map(str::trim)
            .filter(|path| path.starts_with('/'))
            .ok_or("pacman's database folder can't be read")?,
    );
    if !Program::Fakeroot.exists() {
        return Ok(system);
    }
    let private = crate::paths::get_gxserver_paths(None)
        .app_cache_dir
        .join("system-packages")
        .join("pacman");
    let mut refreshed = REFRESHED.lock().unwrap_or_else(|e| e.into_inner());
    let has_lists = std::fs::read_dir(private.join("sync")).is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| entry.path().extension().is_some_and(|ext| ext == "db"))
    });
    // A refresh (or a failed one, offline) is tried again only after the same wait.
    if let Some((at, failure)) = refreshed.as_ref() {
        if at.elapsed() < LISTS_FRESH_FOR {
            return match failure {
                Some(reason) if !has_lists => Err(reason.clone()),
                _ => Ok(private),
            };
        }
    }
    prepare(&private, &system.join("local"))?;
    let private_text = private.to_string_lossy().into_owned();
    let pacman = Program::Pacman.path().to_string_lossy().into_owned();
    let mut args = vec![
        "--",
        pacman.as_str(),
        "-Sy",
        "--dbpath",
        private_text.as_str(),
        "--logfile",
        "/dev/null",
    ];
    // pacman 7's download sandbox can't apply its filesystem rules under fakeroot; `checkupdates`
    // turns that part off the same way. Older pacman has neither the sandbox nor the option.
    if has_sandbox_option() {
        args.push("--disable-sandbox-filesystem");
    }
    let failure = match query_within(Program::Fakeroot, &args, REFRESH_TIMEOUT) {
        Ok(answer) if answer.ok() => None,
        Ok(answer) => Some(
            answer
                .stderr
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("its package lists couldn't be downloaded")
                .to_string(),
        ),
        Err(reason) => Some(reason),
    };
    *refreshed = Some((Instant::now(), failure.clone()));
    match failure {
        Some(reason) if !has_lists => Err(reason),
        _ => Ok(private),
    }
}

/// Whether this pacman knows `--disable-sandbox-filesystem` (pacman 7 and later).
fn has_sandbox_option() -> bool {
    query_text(Program::Pacman, &["-Sh"])
        .is_ok_and(|help| help.contains("--disable-sandbox-filesystem"))
}

/// The private folder, only this account's, with the installed packages (`local`) linked in.
fn prepare(private: &Path, local: &Path) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(private).map_err(|error| error.to_string())?;
    std::fs::set_permissions(private, std::fs::Permissions::from_mode(0o700))
        .map_err(|error| error.to_string())?;
    let link = private.join("local");
    if std::fs::read_link(&link).ok().as_deref() != Some(local) {
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(local, &link).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn ignored(package: &str) -> bool {
    query_text(Program::PacmanConf, &["IgnorePkg"])
        .map(|text| {
            text.split_whitespace().any(|pattern| {
                pattern == package
                    || pattern
                        .strip_suffix('*')
                        .is_some_and(|prefix| package.starts_with(prefix))
            })
        })
        .unwrap_or(false)
}

/// Whether pacman requires a trusted signature on a downloaded package: RemoteFileSigLevel laid
/// over SigLevel over pacman's own default (Optional), as pacman itself merges them.
fn signatures_required() -> Result<bool, String> {
    let mut required = false;
    let mut trust_all = false;
    for key in ["SigLevel", "RemoteFileSigLevel"] {
        for token in query_text(Program::PacmanConf, &[key])?.split_whitespace() {
            match token.strip_prefix("Package").unwrap_or(token) {
                _ if token.starts_with("Database") => {}
                "Required" => required = true,
                "Optional" | "Never" => required = false,
                "TrustAll" => trust_all = true,
                "TrustedOnly" => trust_all = false,
                _ => {}
            }
        }
    }
    Ok(required && !trust_all)
}

/// The repository's first `https` server, else its first `http` one (the signature, not the
/// connection, proves the file).
fn server(repository: &str) -> Result<String, String> {
    let servers = query_text(Program::PacmanConf, &["--repo", repository, "Server"])?;
    let usable = |prefix: &str| {
        servers
            .lines()
            .map(str::trim)
            .find(|server| server.starts_with(prefix) && plain(server, 300, b"-._~:/%+@"))
            .map(str::to_string)
    };
    usable("https://")
        .or_else(|| usable("http://"))
        .ok_or_else(|| format!("the {repository} repository has no server to download from"))
}
