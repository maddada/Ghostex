//! Which package owns an agent CLI, read from the package manager's own database. The name is
//! kept only when it matches that manager's naming rules, since it reaches the root step.
use std::path::PathBuf;

use super::plan::{plain, Manager};
use super::programs::{query, Program};

/// The manager and package that own the first of `paths` any of them knows, pacman first, then
/// dpkg (apt), then rpm (dnf). A file two packages claim is never guessed.
pub(super) fn owner(paths: &[PathBuf]) -> Option<(Manager, String)> {
    for path in paths {
        let Some(path) = path.to_str() else {
            continue;
        };
        if Program::Pacman.exists() {
            if let Some(package) = pacman_owner(path) {
                return Some((Manager::Pacman, package));
            }
        }
        if Program::DpkgQuery.exists() && Program::AptGet.exists() {
            if let Some(package) = dpkg_owner(path) {
                return Some((Manager::Apt, package));
            }
        }
        if Program::Rpm.exists() && Program::Dnf.exists() {
            if let Some(package) = rpm_owner(path) {
                return Some((Manager::Dnf, package));
            }
        }
    }
    None
}

/// Arch's rule: letters, digits and `@._+-`, not starting with `-` or `.`.
pub(super) fn pacman_name(name: &str) -> bool {
    plain(name, 100, b"@._+-") && !name.starts_with(['-', '.']) && name == name.to_lowercase()
}

/// Debian's rule: lowercase letters, digits and `+-.`, starting with a letter or digit.
pub(super) fn debian_name(name: &str) -> bool {
    plain(name, 100, b"+-.")
        && name.len() >= 2
        && !name.starts_with(['-', '.', '+'])
        && name == name.to_lowercase()
}

/// rpm's names: letters, digits and `._+-`, not starting with `-` or `.`.
pub(super) fn rpm_name(name: &str) -> bool {
    plain(name, 100, b"._+-") && !name.starts_with(['-', '.'])
}

fn pacman_owner(path: &str) -> Option<String> {
    let answer = query(Program::Pacman, &["-Qqo", "--", path]).ok()?;
    let lines: Vec<&str> = answer.stdout.lines().map(str::trim).collect();
    match (answer.ok(), lines.as_slice()) {
        (true, [name]) if pacman_name(name) => Some(name.to_string()),
        _ => None,
    }
}

/// `dpkg-query -S` answers `package: /path` (`package:arch` on a multi-arch system, `a, b: /path`
/// when two claim it).
fn dpkg_owner(path: &str) -> Option<String> {
    let answer = query(Program::DpkgQuery, &["-S", "--", path]).ok()?;
    if !answer.ok() {
        return None;
    }
    let mut owners = answer.stdout.lines().filter_map(|line| {
        let (packages, file) = line.rsplit_once(": ")?;
        (file.trim() == path).then_some(packages.trim())
    });
    let packages = owners.next()?;
    if owners.next().is_some() || packages.contains(',') || packages.starts_with("diversion") {
        return None;
    }
    let name = packages.split(':').next()?;
    debian_name(name).then(|| name.to_string())
}

fn rpm_owner(path: &str) -> Option<String> {
    let answer = query(Program::Rpm, &["-qf", "--qf", "%{NAME}\\n", "--", path]).ok()?;
    let lines: Vec<&str> = answer.stdout.lines().map(str::trim).collect();
    match (answer.ok(), lines.as_slice()) {
        (true, [name]) if rpm_name(name) => Some(name.to_string()),
        _ => None,
    }
}
