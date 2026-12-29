//! The programs system-package updates run, always by their absolute system path: never one PATH
//! finds, a setting names or a request carries.
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::managed_tools::run::{output_within, Unfinished};

/// The environment variable a test server sets to a folder of stand-ins (a `pkexec` that logs its
/// arguments, an `omarchy-shell`, a `loginctl`), honoured only by a test server's gxserver.
const STAND_INS: &str = "GXSERVER_TEST_SYSTEM_PACKAGE_BIN";

/// How long a read-only query may take before it counts as no answer.
const QUERY_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Program {
    Pkexec,
    /// The password popup (sudo.rs) and the terminal update (agent_cli/password_runs.rs).
    Sudo,
    Pacman,
    PacmanConf,
    Vercmp,
    Fakeroot,
    DpkgQuery,
    Dpkg,
    AptCache,
    AptGet,
    AptConfig,
    Env,
    Rpm,
    Dnf,
    Loginctl,
    OmarchyShell,
    OmarchySessionLocked,
}

/// Variables that change what a package manager, the loader or a scripting runtime reads, never
/// passed to the programs Ghostex starts: the answers it parses must be the system's own.
const OVERRIDES: [&str; 14] = [
    "APT_CONFIG",
    "DPKG_ADMINDIR",
    "DPKG_ROOT",
    "RPM_CONFIGDIR",
    "FAKEROOTKEY",
    "FAKED_MODE",
    "GCONV_PATH",
    "LOCPATH",
    "NLSPATH",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "PYTHONUSERBASE",
    "PERL5LIB",
];

impl Program {
    /// Where a Linux system keeps it. The root step names only these (after `pkexec`).
    pub(super) fn system_path(self) -> &'static str {
        match self {
            Program::Pkexec => "/usr/bin/pkexec",
            Program::Sudo => "/usr/bin/sudo",
            Program::Pacman => "/usr/bin/pacman",
            Program::PacmanConf => "/usr/bin/pacman-conf",
            Program::Vercmp => "/usr/bin/vercmp",
            Program::Fakeroot => "/usr/bin/fakeroot",
            Program::DpkgQuery => "/usr/bin/dpkg-query",
            Program::Dpkg => "/usr/bin/dpkg",
            Program::AptCache => "/usr/bin/apt-cache",
            Program::AptGet => "/usr/bin/apt-get",
            Program::AptConfig => "/usr/bin/apt-config",
            Program::Env => "/usr/bin/env",
            Program::Rpm => "/usr/bin/rpm",
            Program::Dnf => "/usr/bin/dnf",
            Program::Loginctl => "/usr/bin/loginctl",
            Program::OmarchyShell => "/usr/bin/omarchy-shell",
            Program::OmarchySessionLocked => {
                "/usr/share/omarchy/bin/omarchy-hyprland-session-locked"
            }
        }
    }

    /// The file gxserver starts: the system path, or on a test server its stand-in of the same
    /// name when the stand-in folder has one.
    ///
    /// CDXC:Updates 2026-12-03 WHY: the root step can't be proven with the real `pkexec` (it opens
    /// the user's password prompt), so a debug gxserver on a test server (`cargo xtask
    /// test-server`, recognised by the owner-key file store it alone opts into) may name a folder
    /// of stand-ins. A release build never reads the variable, and while stand-ins are on `pkexec`
    /// and `sudo` are always the folder's own (missing means no prompt), never the system's.
    /// Without a stand-in folder a test server's two name a file that can't exist.
    pub(super) fn path(self) -> PathBuf {
        let system = PathBuf::from(self.system_path());
        match stand_in_folder() {
            Some(folder) => {
                let stand_in = folder.join(system.file_name().unwrap_or_default());
                if matches!(self, Program::Pkexec | Program::Sudo) || stand_in.is_file() {
                    stand_in
                } else {
                    system
                }
            }
            None if matches!(self, Program::Pkexec | Program::Sudo)
                && crate::config::is_test_server() =>
            {
                PathBuf::from("/nonexistent/test-server")
                    .join(system.file_name().unwrap_or_default())
            }
            None => system,
        }
    }

    pub(super) fn exists(self) -> bool {
        self.path().is_file()
    }

    /// The program with a fixed PATH and the C locale (its output is parsed), run from `/` with no
    /// input and without the variables that would change what it reads.
    pub(super) fn command(self) -> Command {
        let mut command = Command::new(self.path());
        command
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("LC_ALL", "C")
            .current_dir("/")
            .stdin(Stdio::null());
        for (name, _) in std::env::vars_os() {
            let text = name.to_string_lossy();
            if text.starts_with("LD_") || OVERRIDES.contains(&text.as_ref()) {
                command.env_remove(&name);
            }
        }
        command
    }
}

/// The test server's stand-in folder, only in a debug gxserver.
#[cfg(debug_assertions)]
fn stand_in_folder() -> Option<PathBuf> {
    if !ghostex_owner_keys::opted_in_to_file_store() {
        return None;
    }
    std::env::var_os(STAND_INS)
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute())
}

#[cfg(not(debug_assertions))]
fn stand_in_folder() -> Option<PathBuf> {
    None
}

/// A finished read-only query.
pub(super) struct Answer {
    pub(super) code: Option<i32>,
    pub(super) stdout: String,
    pub(super) stderr: String,
}

impl Answer {
    pub(super) fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// Runs a read-only query; `Err` when it didn't start or didn't finish in time.
pub(super) fn query(program: Program, args: &[&str]) -> Result<Answer, String> {
    query_within(program, args, QUERY_TIMEOUT)
}

pub(super) fn query_within(
    program: Program,
    args: &[&str],
    timeout: Duration,
) -> Result<Answer, String> {
    let mut command = program.command();
    command.args(args);
    match output_within(command, timeout) {
        Ok(finished) => Ok(Answer {
            code: finished.status.code(),
            stdout: finished.stdout,
            stderr: finished.stderr,
        }),
        Err(Unfinished::Start) => Err(format!("{} didn't start", program.system_path())),
        Err(Unfinished::TimedOut(_)) => {
            Err(format!("{} didn't answer in time", program.system_path()))
        }
    }
}

/// The text of a query that must succeed.
pub(super) fn query_text(program: Program, args: &[&str]) -> Result<String, String> {
    let answer = query(program, args)?;
    if answer.ok() {
        Ok(answer.stdout)
    } else {
        let reason = answer
            .stderr
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or("it failed")
            .to_string();
        Err(reason)
    }
}
