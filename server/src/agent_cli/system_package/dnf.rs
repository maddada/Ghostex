//! dnf (Fedora, RHEL and their derivatives). Shipped without a run on a real Fedora computer
//! (user, 2026-12-03, Q2 "all three"): every step is a read-only query whose answer is checked
//! before the root step may use it.
//!
//! dnf can't simulate an upgrade without root, so the newer package's requirements are checked
//! one by one against what is installed (rpm's own database); a requirement Ghostex can't check
//! (a rich dependency) counts as unmet. Update isn't offered when dnf says the package's
//! repository has signature checks off, and the root step turns them on for it anyway (plan.rs).
use super::owner::rpm_name;
use super::plan::{plain, web_address, Manager, Plan};
use super::programs::{query, query_text, Program};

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
    // With its epoch when it has one, as dnf names versions.
    let installed = query_text(
        Program::Rpm,
        &[
            "-q",
            "--qf",
            "%|EPOCH?{%{EPOCH}:}:{}|%{VERSION}-%{RELEASE}\\t%{ARCH}\\n",
            "--",
            package,
        ],
    )?;
    let (installed, installed_arch) = match installed
        .lines()
        .map(str::trim)
        .collect::<Vec<_>>()
        .as_slice()
    {
        [line] => match line.split_once('\t') {
            Some((version, arch)) if version_text(version) && plain(arch, 32, b"_") => {
                (version.to_string(), arch.to_string())
            }
            _ => return Err("its installed version can't be read".to_string()),
        },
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
    // The new package is built for this computer as the installed one was (or for any): a name
    // that ends in anything else (`.rpm`) is never passed on.
    if (arch != "noarch" && arch != installed_arch)
        || !version_text(version)
        || !plain(repository, 100, b"._:-")
        || repository.starts_with('-')
    {
        return Err("dnf's answer can't be read".to_string());
    }
    plan.candidate = Some(version.to_string());
    plan.repository = Some(repository.to_string());
    let target = format!("{package}-{version}.{arch}");
    if !signatures_checked(repository)? {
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
    if !plain(name, 255, b"._+-()/:,=") || name.starts_with('-') {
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

/// Whether dnf checks the signatures of `repository`'s packages, as dnf itself reads its whole
/// configuration (dnf5's `repo info`: "Verify packages"). dnf4 has no such answer; there the root
/// step's own `<repo>.gpgcheck=1` (plan.rs) is the check, and a package that fails it is refused
/// then.
fn signatures_checked(repository: &str) -> Result<bool, String> {
    let answer = query(
        Program::Dnf,
        &["-q", "-C", "repo", "info", "--", repository],
    )?;
    if !answer.ok() {
        return Ok(true);
    }
    let verify = answer.stdout.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "Verify packages").then(|| value.trim().to_string())
    });
    match verify.as_deref() {
        Some("true") => Ok(true),
        Some("false") => Ok(false),
        _ => Err("dnf's repository settings can't be read".to_string()),
    }
}
