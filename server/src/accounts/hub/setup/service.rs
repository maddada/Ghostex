//! Keeping a CLIProxyAPI hub running: finding the background service a hub already runs as (a
//! systemd user unit on Linux, a LaunchAgent on macOS), restarting it, or adding Ghostex's own.

use std::path::{Path, PathBuf};
use std::process::Stdio;

/// A hub already set up as a background service on this computer.
pub(crate) struct Existing {
    /// The systemd unit's file name, or the LaunchAgent's label.
    pub(crate) name: String,
    pub(crate) binary: PathBuf,
    pub(crate) config: PathBuf,
}

/// Ghostex's own service for a hub it installed.
pub(crate) const OWN_NAME: &str = "ghostex-cliproxyapi";

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn runs_cliproxyapi(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("cli-proxy-api") || lower.contains("cliproxyapi")
}

/// The config path in a hub's command line (`-config <path>` or `--config <path>`).
fn config_in(arguments: &[String]) -> Option<PathBuf> {
    arguments.iter().enumerate().find_map(|(index, argument)| {
        if let Some(path) = argument
            .strip_prefix("-config=")
            .or_else(|| argument.strip_prefix("--config="))
        {
            return Some(PathBuf::from(path));
        }
        matches!(argument.as_str(), "-config" | "--config")
            .then(|| arguments.get(index + 1).map(PathBuf::from))
            .flatten()
    })
}

fn run(program: &str, arguments: &[&str]) -> Result<(), String> {
    let output = crate::platform::process::background_command(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not run {program}: {error}"))?;
    if output.status.success() {
        return Ok(());
    }
    Err(format!(
        "{program} {} failed: {}",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stderr).trim()
    ))
}

/// A hub this computer already runs as a background service.
pub(crate) fn find_existing() -> Option<Existing> {
    if cfg!(target_os = "macos") {
        find_launch_agent()
    } else {
        find_systemd_unit()
    }
}

fn find_systemd_unit() -> Option<Existing> {
    let home = home();
    let folder = home.join(".config/systemd/user");
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "service"))
        .collect();
    entries.sort();
    entries.into_iter().find_map(|path| {
        let text = std::fs::read_to_string(&path).ok()?;
        let exec = text
            .lines()
            .find_map(|line| line.trim().strip_prefix("ExecStart="))?;
        if !runs_cliproxyapi(exec) {
            return None;
        }
        let expand = |word: &str| word.replace("%h", &home.to_string_lossy());
        let words: Vec<String> = exec
            .trim_start_matches(['-', '@', '+', '!'])
            .split_whitespace()
            .map(expand)
            .collect();
        Some(Existing {
            name: path.file_name()?.to_string_lossy().into_owned(),
            binary: PathBuf::from(words.first()?),
            config: config_in(&words)?,
        })
    })
}

/// The `<string>` values of a plist key's array, in order.
fn plist_strings(text: &str, key: &str) -> Vec<String> {
    let Some(after) = text.split(&format!("<key>{key}</key>")).nth(1) else {
        return Vec::new();
    };
    let body = after.split("</array>").next().unwrap_or_default();
    body.split("<string>")
        .skip(1)
        .filter_map(|part| part.split("</string>").next())
        .map(|value| value.trim().to_string())
        .collect()
}

fn find_launch_agent() -> Option<Existing> {
    let folder = home().join("Library/LaunchAgents");
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&folder)
        .ok()?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "plist"))
        .collect();
    entries.sort();
    entries.into_iter().find_map(|path| {
        let text = std::fs::read_to_string(&path).ok()?;
        let arguments = plist_strings(&text, "ProgramArguments");
        if !arguments
            .first()
            .is_some_and(|binary| runs_cliproxyapi(binary))
        {
            return None;
        }
        let label = text
            .split("<key>Label</key>")
            .nth(1)?
            .split("<string>")
            .nth(1)?
            .split("</string>")
            .next()?
            .trim()
            .to_string();
        Some(Existing {
            name: label,
            binary: PathBuf::from(&arguments[0]),
            config: config_in(&arguments)?,
        })
    })
}

fn user_id() -> Result<String, String> {
    let output = crate::platform::process::background_command("id")
        .arg("-u")
        .stdin(Stdio::null())
        .output()
        .map_err(|error| format!("Could not run id: {error}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// Restarts a hub's service so it reads its changed config.
pub(crate) fn restart(name: &str) -> Result<(), String> {
    if cfg!(target_os = "macos") {
        let target = format!("gui/{}/{name}", user_id()?);
        return run("launchctl", &["kickstart", "-k", &target]);
    }
    run("systemctl", &["--user", "restart", name])
}

/// Adds Ghostex's own service for a hub it installed and starts it. Answers a note when the hub
/// may stop after the user logs out.
pub(crate) fn install_and_start(binary: &Path, config: &Path) -> Result<Option<String>, String> {
    let folder = config.parent().map(Path::to_path_buf).unwrap_or_else(home);
    if cfg!(target_os = "macos") {
        let agents = home().join("Library/LaunchAgents");
        std::fs::create_dir_all(&agents).map_err(|error| error.to_string())?;
        let plist = agents.join("dev.ghostex.cliproxyapi.plist");
        let log = home().join("Library/Logs/ghostex-cliproxyapi.log");
        let text = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
<plist version=\"1.0\">\n<dict>\n\
  <key>Label</key><string>dev.ghostex.cliproxyapi</string>\n\
  <key>ProgramArguments</key>\n  <array>\n    <string>{binary}</string>\n    <string>-config</string>\n    <string>{config}</string>\n  </array>\n\
  <key>WorkingDirectory</key><string>{folder}</string>\n\
  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n\
  <key>StandardOutPath</key><string>{log}</string>\n  <key>StandardErrorPath</key><string>{log}</string>\n\
</dict>\n</plist>\n",
            binary = binary.display(),
            config = config.display(),
            folder = folder.display(),
            log = log.display(),
        );
        std::fs::write(&plist, text).map_err(|error| error.to_string())?;
        let domain = format!("gui/{}", user_id()?);
        let _ = run(
            "launchctl",
            &["bootout", &format!("{domain}/dev.ghostex.cliproxyapi")],
        );
        run(
            "launchctl",
            &["bootstrap", &domain, &plist.to_string_lossy()],
        )?;
        return Ok(None);
    }
    let units = home().join(".config/systemd/user");
    std::fs::create_dir_all(&units).map_err(|error| error.to_string())?;
    let unit = format!("{OWN_NAME}.service");
    let text = format!(
        "[Unit]\n\
Description=CLIProxyAPI hub (set up by Ghostex)\n\
After=network-online.target\n\
Wants=network-online.target\n\
StartLimitIntervalSec=0\n\n\
[Service]\n\
Type=simple\n\
WorkingDirectory={folder}\n\
ExecStart={binary} -config {config}\n\
# Restarts also cover a boot where the Tailscale address isn't there yet.\n\
Restart=always\n\
RestartSec=5\n\
UMask=0077\n\
NoNewPrivileges=yes\n\n\
[Install]\n\
WantedBy=default.target\n",
        folder = folder.display(),
        binary = binary.display(),
        config = config.display(),
    );
    std::fs::write(units.join(&unit), text).map_err(|error| error.to_string())?;
    run("systemctl", &["--user", "daemon-reload"])?;
    run("systemctl", &["--user", "enable", "--now", &unit])?;
    // Without lingering, systemd stops user services when the user's last session ends.
    let user = std::env::var("USER").unwrap_or_default();
    Ok(run("loginctl", &["enable-linger", &user]).err().map(|_| {
        "The hub stops when you log out of this computer. To keep it running, run `loginctl enable-linger` there.".to_string()
    }))
}
