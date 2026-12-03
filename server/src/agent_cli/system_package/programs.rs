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
}

impl Program {
    /// Where a Linux system keeps it. The root step names only these (after `pkexec`).
    pub(super) fn system_path(self) -> &'static str {
        match self {
            Program::Pkexec => "/usr/bin/pkexec",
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
        }
    }

    /// The file gxserver starts: the system path, or on a test server its stand-in of the same
    /// name when the stand-in folder has one.
    ///
    /// CDXC:Updates 2026-12-03 WHY: the root step can't be proven with the real `pkexec` (it opens
    /// the user's password prompt), so a test server (`cargo xtask test-server`, recognised by the
    /// owner-key file store it alone opts into) may name a folder of stand-ins. A real install's
    /// gxserver has no `GHOSTEX_HOME`, so the variable is ignored there.
    pub(super) fn path(self) -> PathBuf {
        let system = PathBuf::from(self.system_path());
        if !ghostex_owner_keys::opted_in_to_file_store() {
            return system;
        }
        let Some(folder) = std::env::var_os(STAND_INS).map(PathBuf::from) else {
            return system;
        };
        let name = system.file_name().map(PathBuf::from).unwrap_or_default();
        let stand_in = folder.join(name);
        if folder.is_absolute() && stand_in.is_file() {
            stand_in
        } else {
            system
        }
    }

    pub(super) fn exists(self) -> bool {
        self.path().is_file()
    }

    /// The program with a fixed PATH and the C locale (its output is parsed), no input.
    pub(super) fn command(self) -> Command {
        let mut command = Command::new(self.path());
        command
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("LC_ALL", "C")
            .stdin(Stdio::null());
        command
    }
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
