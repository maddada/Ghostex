//! What one system-package update would do: the package that owns an agent CLI, the newer version
//! its package manager would install, and why Ghostex won't run it when it won't.
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use super::programs::Program;
use super::{apt, dnf, owner, pacman};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Manager {
    Pacman,
    Apt,
    Dnf,
}

impl Manager {
    /// The method id and the word the Updates row shows ("Agent · pacman").
    pub(crate) fn id(self) -> &'static str {
        match self {
            Manager::Pacman => "pacman",
            Manager::Apt => "apt",
            Manager::Dnf => "dnf",
        }
    }

    pub(crate) fn parse(text: &str) -> Option<Self> {
        match text {
            "pacman" => Some(Manager::Pacman),
            "apt" => Some(Manager::Apt),
            "dnf" => Some(Manager::Dnf),
            _ => None,
        }
    }

    /// The program and arguments the root step runs for `plans`, each target a [`Plan`]'s own.
    /// Nothing in it comes from a request, a setting, PATH or the CLI's output: the program is
    /// its system path and every target and repository was read from the manager's own database
    /// and checked.
    ///
    /// CDXC:Updates 2026-12-03 WHY: the command line turns the package manager's signature checks
    /// on itself rather than trusting the configuration it read: apt's `-o …=false` options, and
    /// for dnf the repository's own `<repo>.gpgcheck=1` with only the plans' repositories enabled
    /// (dnf5 5.4 ignores a global `gpgcheck=1` for a repository set to 0; the per-repository
    /// option was proven to refuse an unsigned package there). `--` ends the options before the
    /// targets.
    fn root_args(self, plans: &[&Plan]) -> Vec<String> {
        let mut args: Vec<String> = match self {
            // pacman checks each download's signature (RemoteFileSigLevel, checked in pacman.rs).
            Manager::Pacman => vec![
                Program::Pacman.system_path().into(),
                "-U".into(),
                "--noconfirm".into(),
            ],
            Manager::Apt => {
                let mut args: Vec<String> = vec![
                    Program::Env.system_path().into(),
                    "DEBIAN_FRONTEND=noninteractive".into(),
                    Program::AptGet.system_path().into(),
                    "install".into(),
                    "--only-upgrade".into(),
                    "--no-install-recommends".into(),
                    "-y".into(),
                ];
                for option in [
                    "Dpkg::Options::=--force-confdef",
                    "Dpkg::Options::=--force-confold",
                    "APT::Get::AllowUnauthenticated=false",
                    "APT::Get::force-yes=false",
                    "Acquire::AllowInsecureRepositories=false",
                    "Acquire::AllowDowngradeToInsecureRepositories=false",
                ] {
                    args.extend(["-o".to_string(), option.to_string()]);
                }
                args
            }
            Manager::Dnf => {
                let mut args: Vec<String> = vec![
                    Program::Dnf.system_path().into(),
                    "upgrade".into(),
                    "-y".into(),
                    "--setopt=install_weak_deps=False".into(),
                    "--setopt=gpgcheck=1".into(),
                    "--setopt=localpkg_gpgcheck=1".into(),
                    "--disablerepo=*".into(),
                ];
                let mut repositories: Vec<&str> = Vec::new();
                for plan in plans {
                    if let Some(repository) = plan.repository.as_deref() {
                        if !repositories.contains(&repository) {
                            repositories.push(repository);
                        }
                    }
                }
                for repository in repositories {
                    args.push(format!("--enablerepo={repository}"));
                    args.push(format!("--setopt={repository}.gpgcheck=1"));
                }
                args
            }
        };
        args.push("--".into());
        args.extend(plans.iter().filter_map(|plan| plan.target.clone()));
        args
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Plan {
    pub(crate) manager: Manager,
    pub(crate) package: String,
    /// The installed package's version (`2.1.332-1`).
    pub(crate) installed: Option<String>,
    /// The newer version the manager would install; `None` when there is none (or no answer).
    pub(crate) candidate: Option<String>,
    pub(crate) repository: Option<String>,
    /// The project's page from the package's own record, for Release page.
    pub(crate) homepage: Option<String>,
    /// Why Ghostex won't install it (or can't tell), in plain words.
    pub(crate) refusal: Option<String>,
    /// What the root step installs: a package URL (pacman), `name=version` (apt) or
    /// `name-version.arch` (dnf).
    pub(super) target: Option<String>,
    /// What someone types in a terminal to install the same update.
    pub(crate) command: String,
}

impl Plan {
    pub(super) fn new(manager: Manager, package: &str, command: String) -> Self {
        Self {
            manager,
            package: package.to_string(),
            installed: None,
            candidate: None,
            repository: None,
            homepage: None,
            refusal: None,
            target: None,
            command,
        }
    }

    /// Whether Update can run it: a newer version, nothing against it, and its target.
    pub(crate) fn ready(&self) -> bool {
        self.candidate.is_some() && self.refusal.is_none() && self.target.is_some()
    }

    /// What one click does, for the row's line and the method's tooltip.
    pub(crate) fn plan_line(&self) -> Option<String> {
        let version = self.candidate.as_deref()?;
        let from = self
            .repository
            .as_deref()
            .map(|repository| format!(" from the {repository} repository"))
            .unwrap_or_default();
        Some(format!(
            "Update asks for your password, then {} installs {} {version}{from}.",
            self.manager.id(),
            self.package
        ))
    }

    /// `systemPackage` in the agent's state (agent_cli/endpoint.rs), read by updates/items.rs.
    pub(crate) fn json(&self) -> Value {
        json!({
            "manager": self.manager.id(),
            "package": self.package,
            "installed": self.installed,
            "candidate": self.candidate,
            "repository": self.repository,
            "homepage": self.homepage,
            "refusal": self.refusal,
            "plan": self.plan_line(),
            "command": self.command,
        })
    }
}

/// The argv for `plans` (one manager's, each [`Plan::ready`]), `pkexec` first; `None` when
/// they aren't one manager's or one isn't ready.
pub(crate) fn root_argv(plans: &[Plan]) -> Option<Vec<String>> {
    let manager = plans.first()?.manager;
    if plans.iter().any(|plan| {
        plan.manager != manager
            || !plan.ready()
            || (manager == Manager::Dnf && plan.repository.is_none())
    }) {
        return None;
    }
    let plans: Vec<&Plan> = plans.iter().collect();
    let mut argv = vec![
        Program::Pkexec.path().to_string_lossy().into_owned(),
        // No text-mode password question on gxserver's own terminal: no prompt fails at once.
        "--disable-internal-agent".to_string(),
    ];
    argv.extend(manager.root_args(&plans));
    Some(argv)
}

/// The argv the terminal update runs for `plans` (one manager's, each [`Plan::ready`]), `sudo`
/// first, the way [`root_argv`] builds the system prompt's; `None` when they aren't one manager's
/// or one isn't ready.
pub(crate) fn sudo_argv(plans: &[Plan]) -> Option<Vec<String>> {
    let mut argv = root_argv(plans)?;
    argv.splice(0..2, [Program::Sudo.path().to_string_lossy().into_owned()]);
    Some(argv)
}

/// `sudo -v`: asks for the password (the terminal update's first step) without running anything.
pub(crate) fn sudo_validate_argv() -> Vec<String> {
    vec![
        Program::Sudo.path().to_string_lossy().into_owned(),
        "-v".to_string(),
    ]
}

/// The system-package update of the agent CLI `binary` at `executable` (an Omarchy account
/// dispatcher is read as the CLI it runs), or `None` when no package manager Ghostex knows owns
/// it. Blocking: it asks the package manager.
///
/// CDXC:Updates 2026-12-03 WHY: the CLI must be found in a system program folder under its own
/// name before it is resolved: a link elsewhere on PATH (any program can make one in a folder of
/// the user's) would otherwise name another system package for the agent's Update.
pub(crate) fn plan_for(executable: &str, binary: &str) -> Option<Plan> {
    let (manager, package) = system_owner(executable, binary)?;
    Some(match manager {
        Manager::Pacman => pacman::plan(&package),
        Manager::Apt => apt::plan(&package),
        Manager::Dnf => dnf::plan(&package),
    })
}

/// The manager and package that own the agent CLI `binary` at `executable` (read the way
/// [`plan_for`] reads it), without asking for its update. Blocking.
pub(crate) fn system_owner(executable: &str, binary: &str) -> Option<(Manager, String)> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let cli = super::super::catalog::omarchy_dispatched_cli(executable)
        .unwrap_or_else(|| PathBuf::from(executable));
    if !in_system_folder(&cli) || cli.file_name() != Some(std::ffi::OsStr::new(binary)) {
        return None;
    }
    let real = std::fs::canonicalize(&cli).ok()?;
    owner::owner(&owner_paths(&cli, &real))
}

/// The paths whose owner decides which package the CLI at `cli` (a file in a system program
/// folder that resolves to `real`) belongs to.
///
/// CDXC:Updates 2026-12-23 WHY: a package may keep the program elsewhere and only link it from
/// `/usr/bin` (Arch's `openai-codex` in `/usr/lib/openai-codex`, the AUR's `github-copilot-cli`
/// in `/usr/lib/node_modules` and `hermes-agent` in `/opt`). Judged by folder, those looked like
/// the CLI's own install or npm's, and Update ran an updater that refuses. For such a link only the
/// file it leads to counts, never the link: a package still claims `/usr/bin/codex` after someone
/// pointed it at a copy of their own.
fn owner_paths(cli: &Path, real: &Path) -> Vec<PathBuf> {
    let normalized = real.to_string_lossy().to_lowercase();
    if super::super::catalog::linux_system_package(&normalized) {
        candidates(cli, real)
    } else {
        vec![real.to_path_buf()]
    }
}

/// `sudo` and the command that removes `package` (the switch to an agent's own installer,
/// agent_cli/switch_runs.rs). The package name was read from the manager's own database.
pub(crate) fn remove_argv(manager: Manager, package: &str) -> Vec<String> {
    let mut argv = vec![Program::Sudo.path().to_string_lossy().into_owned()];
    match manager {
        Manager::Pacman => argv.extend([
            Program::Pacman.system_path().to_string(),
            "-R".to_string(),
            "--noconfirm".to_string(),
        ]),
        Manager::Apt => argv.extend([
            Program::Env.system_path().to_string(),
            "DEBIAN_FRONTEND=noninteractive".to_string(),
            Program::AptGet.system_path().to_string(),
            "remove".to_string(),
            "-y".to_string(),
        ]),
        Manager::Dnf => argv.extend([
            Program::Dnf.system_path().to_string(),
            "remove".to_string(),
            "-y".to_string(),
        ]),
    }
    argv.extend(["--".to_string(), package.to_string()]);
    argv
}

/// The same update read again just before the password prompt opens, pacman's from lists
/// downloaded for it alone (pacman.rs): what the root step installs never comes from a copy made
/// earlier.
pub(crate) fn plan_again(plan: &Plan) -> Plan {
    match plan.manager {
        Manager::Pacman => pacman::plan_for_root(&plan.package),
        Manager::Apt => apt::plan(&plan.package),
        Manager::Dnf => dnf::plan(&plan.package),
    }
}

/// Whether `path` is a file named directly in `/usr/bin`, `/usr/sbin`, `/bin` or `/sbin`.
fn in_system_folder(path: &Path) -> bool {
    use std::path::Component;
    let mut components = path.components();
    if components.next() != Some(Component::RootDir) {
        return false;
    }
    let names: Vec<&std::ffi::OsStr> = components
        .map(|component| match component {
            Component::Normal(name) => Some(name),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    matches!(
        names.as_slice(),
        [usr, folder, _] if *usr == "usr" && (*folder == "bin" || *folder == "sbin")
    ) || matches!(names.as_slice(), [folder, _] if *folder == "bin" || *folder == "sbin")
}

/// The paths a package database may record the CLI under: as found, resolved, and its other
/// spelling on a merged-`/usr` system (`/bin/x` and `/usr/bin/x`).
fn candidates(cli: &Path, real: &Path) -> Vec<PathBuf> {
    let mut paths = vec![cli.to_path_buf(), real.to_path_buf()];
    for path in [cli, real] {
        let text = path.to_string_lossy();
        let other = match text.strip_prefix("/usr") {
            Some(rest) if rest.starts_with("/bin/") || rest.starts_with("/sbin/") => {
                rest.to_string()
            }
            _ if text.starts_with("/bin/") || text.starts_with("/sbin/") => format!("/usr{text}"),
            _ => continue,
        };
        paths.push(PathBuf::from(other));
    }
    paths.dedup();
    paths
}

/// Whether `text` is 1 to `max` characters, each a letter, a digit or one of `extra`.
pub(super) fn plain(text: &str, max: usize, extra: &[u8]) -> bool {
    !text.is_empty()
        && text.len() <= max
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || extra.contains(&byte))
}

/// A web address from a package record, kept only when it is a plain `http(s)` one.
pub(super) fn web_address(text: &str) -> Option<String> {
    let text = text.trim();
    ((text.starts_with("https://") || text.starts_with("http://"))
        && plain(text, 300, b"-._~:/?#@!$&'()*+,;=%"))
    .then(|| text.to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn asked(cli: &str, real: &str) -> Vec<String> {
        owner_paths(Path::new(cli), Path::new(real))
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn a_link_out_of_the_program_folders_is_judged_by_the_file_it_leads_to() {
        for real in [
            "/usr/lib/openai-codex/bin/codex",
            "/usr/lib/node_modules/@openai/codex/bin/codex.js",
            "/opt/codex/codex",
            "/home/me/.local/bin/codex",
        ] {
            assert_eq!(asked("/usr/bin/codex", real), [real]);
        }
    }

    #[test]
    fn a_program_in_the_program_folders_is_asked_under_both_spellings() {
        assert_eq!(
            asked("/bin/claude", "/usr/bin/claude"),
            ["/bin/claude", "/usr/bin/claude", "/bin/claude"]
        );
    }

    #[test]
    fn a_cli_outside_the_program_folders_has_no_system_owner() {
        assert_eq!(system_owner("/usr/local/bin/codex", "codex"), None);
        assert_eq!(system_owner("/home/me/.local/bin/codex", "codex"), None);
        // Under another name it is not the agent's own program.
        assert_eq!(system_owner("/usr/bin/env", "codex"), None);
    }
}
