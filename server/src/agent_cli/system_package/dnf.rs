//! dnf (Fedora, RHEL and their derivatives). Shipped without a run on a real Fedora computer
//! (user, 2026-12-03, Q2 "all three"): every step is a read-only query whose answer is checked
//! before the root step may use it.
//!
//! dnf can't simulate an upgrade without root, so the newer package's requirements are checked
//! one by one against what is installed (rpm's own database); a requirement Ghostex can't check
//! (a rich dependency) counts as unmet. Update is offered only when the package's repository has
//! signature checks on.
use std::path::Path;

use super::owner::rpm_name;
use super::plan::{plain, web_address, Manager, Plan};
use super::programs::{query, query_text, Program};

/// Where dnf keeps repository definitions (dnf5 adds the distribution's own folder).
const REPO_FOLDERS: [&str; 3] = [
    "/etc/yum.repos.d",
    "/etc/distro.repos.d",
    "/usr/share/dnf5/repos.d",
];

pub(super) fn plan(package: &str) -> Plan {
    let plan = Plan::new(Manager::Dnf, package, format!("sudo dnf upgrade {package}"));
    let mut plan = plan;
    if let Err(reason) = read(&mut plan, package) {
        plan.candidate = None;
        plan.refusal = Some(format!(
            "Ghostex couldn't ask dnf about {package}: {reason}."
        ));
    }
    plan
}

fn read(plan: &mut Plan, package: &str) -> Result<(), String> {
    if !rpm_name(package) {
        return Err("its package name can't be used".to_string());
    }
    let installed = query_text(
        Program::Rpm,
        &["-q", "--qf", "%{VERSION}-%{RELEASE}\\n", "--", package],
    )?;
    let installed = match installed
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [version] if version_text(version) => version.to_string(),
        _ => return Err("its installed version can't be read".to_string()),
    };
    plan.installed = Some(installed);
    plan.homepage = query_text(Program::Rpm, &["-q", "--qf", "%{URL}\\n", "--", package])
        .ok()
        .and_then(|text| web_address(text.lines().next().unwrap_or_default()));
    // 100: an update is listed; 0: none.
    let check = query(Program::Dnf, &["-q", "check-upgrade", package])?;
    match check.code {
        Some(0) => return Ok(()),
        Some(100) => {}
        _ => return Err("its update check failed".to_string()),
    }
    let Some((arch, version, repository)) = check.stdout.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [nevra, version, repository] = fields.as_slice() else {
            return None;
        };
        let (name, arch) = nevra.rsplit_once('.')?;
        (name == package).then_some((arch, *version, *repository))
    }) else {
        return Ok(());
    };
    if !plain(arch, 32, b"_") || !version_text(version) || !plain(repository, 100, b"._:-") {
        return Err("dnf's answer can't be read".to_string());
    }
    plan.candidate = Some(version.to_string());
    plan.repository = Some(repository.to_string());
    let target = format!("{package}-{version}.{arch}");
    if !signatures_checked(repository) {
        plan.refusal = Some(format!(
            "Ghostex couldn't confirm dnf checks the signatures of the {repository} repository, so it won't install {package} for you."
        ));
        return Ok(());
    }
    if !requirements_met(&target)? {
        plan.refusal = Some(format!(
            "{package} {version} needs other packages changed too. Run a full system update (sudo dnf upgrade) in a terminal first."
        ));
        return Ok(());
    }
    plan.target = Some(target);
    Ok(())
}

/// An rpm version-release, with its epoch when it has one (`1:2.4.4-1.fc41`).
fn version_text(text: &str) -> bool {
    plain(text, 100, b"._+~^:-")
}

/// Whether every requirement of the newer package is met by what is installed now.
fn requirements_met(target: &str) -> Result<bool, String> {
    let requires = query_text(Program::Dnf, &["-q", "repoquery", "--requires", target])?;
    for requirement in requires
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
    {
        if requirement.starts_with("rpmlib(") {
            continue;
        }
        if requirement.starts_with('(') || !met(requirement)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// One requirement: `name`, or `name <op> version`, met by an installed package's provide.
fn met(requirement: &str) -> Result<bool, String> {
    let parts: Vec<&str> = requirement.split_whitespace().collect();
    let (name, wanted) = match parts.as_slice() {
        [name] => (*name, None),
        [name, op, version] if version_text(version) => (*name, Some((*op, *version))),
        _ => return Ok(false),
    };
    if !plain(name, 255, b"._+-()/:,=") {
        return Ok(false);
    }
    let provides = query(
        Program::Rpm,
        &[
            "-q",
            "--whatprovides",
            name,
            "--qf",
            "[%{PROVIDENAME}\\t%{PROVIDEVERSION}\\n]",
        ],
    )?;
    if !provides.ok() {
        return Ok(false);
    }
    let Some((op, version)) = wanted else {
        return Ok(true);
    };
    for line in provides.stdout.lines() {
        let Some((provided, have)) = line.split_once('\t') else {
            continue;
        };
        if provided != name || !version_text(have) {
            continue;
        }
        let order = vercmp(have, version)?;
        let ok = match op {
            "=" => order == 0,
            ">=" => order >= 0,
            ">" => order > 0,
            "<=" => order <= 0,
            "<" => order < 0,
            _ => false,
        };
        if ok {
            return Ok(true);
        }
    }
    Ok(false)
}

/// rpm's own version order (its Lua `rpm.vercmp`): 1, 0 or -1. Both sides were checked by
/// [`version_text`], so neither can leave the quotes.
fn vercmp(left: &str, right: &str) -> Result<i32, String> {
    let text = query_text(
        Program::Rpm,
        &[
            "--eval",
            &format!("%{{lua: print(rpm.vercmp(\"{left}\", \"{right}\"))}}"),
        ],
    )?;
    text.trim()
        .parse()
        .map_err(|_| "rpm couldn't compare versions".to_string())
}

/// Whether dnf checks the signatures of `repository`'s packages: its own `gpgcheck` (dnf4) or
/// `pkg_gpgcheck` (dnf5), else the one in dnf.conf's `[main]`. Not found counts as off.
fn signatures_checked(repository: &str) -> bool {
    let section = format!("[{repository}]");
    let mut repo_setting = None;
    for folder in REPO_FOLDERS {
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("repo") {
                continue;
            }
            if let Some(setting) = setting_in(&path, &section) {
                repo_setting = Some(setting);
            }
        }
    }
    repo_setting
        .or_else(|| setting_in(Path::new("/etc/dnf/dnf.conf"), "[main]"))
        .is_some_and(|on| on)
}

/// `gpgcheck` or `pkg_gpgcheck` in `section` of an ini file, when set.
fn setting_in(path: &Path, section: &str) -> Option<bool> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut inside = false;
    let mut found = None;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == section;
            continue;
        }
        if !inside {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if matches!(key.trim(), "gpgcheck" | "pkg_gpgcheck") {
            found = Some(matches!(
                value.trim().to_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            ));
        }
    }
    found
}
