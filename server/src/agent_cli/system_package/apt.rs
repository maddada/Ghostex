//! apt (Debian, Ubuntu and their derivatives). Shipped without a run on a real Debian or Ubuntu
//! computer (user, 2026-12-03, Q2 "all three"): every step is a read-only query whose answer is
//! checked before the root step may use it.
//!
//! Ghostex never runs `apt update`: it reads the candidate from the lists the system already has
//! (Debian and Ubuntu refresh them daily), and offers Update only when apt's own simulation
//! installs that package alone, removes nothing, and every download is authenticated.
use super::owner::debian_name;
use super::plan::{plain, web_address, Manager, Plan};
use super::programs::{query, query_text, Program};

pub(super) fn plan(package: &str) -> Plan {
    let plan = Plan::new(
        Manager::Apt,
        package,
        format!("sudo apt-get install --only-upgrade {package}"),
    );
    let mut plan = plan;
    if let Err(reason) = read(&mut plan, package) {
        plan.candidate = None;
        plan.refusal = Some(format!(
            "Ghostex couldn't ask apt about {package}: {reason}."
        ));
    }
    plan
}

fn read(plan: &mut Plan, package: &str) -> Result<(), String> {
    if !debian_name(package) {
        return Err("its package name can't be used".to_string());
    }
    let answer = query_text(
        Program::DpkgQuery,
        &["-W", "-f=${db:Status-Status}\t${Version}", "--", package],
    )?;
    let (status, installed) = answer
        .trim()
        .split_once('\t')
        .ok_or("its installed version can't be read")?;
    if !version_text(installed) {
        return Err("its installed version can't be read".to_string());
    }
    // An install dpkg didn't finish (unpacked, half-configured) has the new version's number but
    // isn't installed: it never counts as that version.
    if status != "installed" {
        plan.refusal = Some(format!(
            "{package} isn't fully installed. Run sudo dpkg --configure -a in a terminal to finish it."
        ));
        return Ok(());
    }
    plan.installed = Some(installed.to_string());
    plan.homepage = query_text(Program::DpkgQuery, &["-W", "-f=${Homepage}", "--", package])
        .ok()
        .and_then(|text| web_address(&text));
    let policy = query_text(Program::AptCache, &["policy", package])?;
    let candidate = policy
        .lines()
        .find_map(|line| line.trim().strip_prefix("Candidate:"))
        .map(str::trim)
        .ok_or("apt named no candidate")?;
    if candidate == "(none)" {
        plan.refusal = Some(format!(
            "{package} isn't in any repository this computer uses, so Ghostex can't tell if it has an update. Update it the way you installed it."
        ));
        return Ok(());
    }
    if !version_text(candidate) {
        return Err("apt's candidate version can't be read".to_string());
    }
    let newer = query(
        Program::Dpkg,
        &["--compare-versions", candidate, "gt", installed],
    )?;
    if !newer.ok() {
        return Ok(());
    }
    plan.candidate = Some(candidate.to_string());
    if insecure_settings()? {
        plan.refusal = Some("apt is set to install packages it can't authenticate, so Ghostex won't install them for you.".to_string());
        return Ok(());
    }
    let simulation = query(
        Program::AptGet,
        &[
            "-s",
            "-o",
            "Debug::NoLocking=1",
            "--no-install-recommends",
            "install",
            "--only-upgrade",
            &format!("{package}={candidate}"),
        ],
    )?;
    let output = format!("{}\n{}", simulation.stdout, simulation.stderr);
    if output.contains("cannot be authenticated") {
        plan.refusal = Some(format!(
            "apt can't authenticate {package} {candidate}, so Ghostex won't install it."
        ));
        return Ok(());
    }
    let installs: Vec<&str> = simulation
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("Inst "))
        .collect();
    let removes = simulation
        .stdout
        .lines()
        .any(|line| line.starts_with("Remv "));
    let only_this = installs.len() == 1
        && installs[0]
            .split_whitespace()
            .next()
            .is_some_and(|name| name.split(':').next() == Some(package));
    if !simulation.ok() || removes || !only_this {
        plan.refusal = Some(format!(
            "{package} {candidate} needs other packages changed too. Run a full system update (sudo apt update && sudo apt upgrade) in a terminal first."
        ));
        return Ok(());
    }
    plan.repository = repository(installs[0]);
    plan.target = Some(format!("{package}={candidate}"));
    Ok(())
}

/// A Debian version (`1:2.4.4-1ubuntu1~24.04`).
fn version_text(text: &str) -> bool {
    plain(text, 100, b".+~:-")
}

/// The origin in a simulation's `Inst name [old] (new Origin:release/suite [arch])` line.
fn repository(line: &str) -> Option<String> {
    let inside = line.split_once('(')?.1.split_once(')')?.0;
    let mut words = inside.split_whitespace().skip(1);
    let origin = words.next()?;
    (!origin.starts_with('[') && plain(origin, 64, b".:/_+-")).then(|| origin.to_string())
}

/// Whether apt is set to accept what it can't authenticate.
fn insecure_settings() -> Result<bool, String> {
    let dump = query_text(Program::AptConfig, &["dump"])?;
    Ok(dump.lines().any(|line| {
        let mut parts = line.splitn(2, ' ');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            return false;
        };
        let on = matches!(
            value
                .trim()
                .trim_end_matches(';')
                .trim_matches('"')
                .to_lowercase()
                .as_str(),
            "true" | "1" | "yes" | "on"
        );
        on && matches!(
            key,
            "APT::Get::AllowUnauthenticated"
                | "Acquire::AllowInsecureRepositories"
                | "Acquire::AllowDowngradeToInsecureRepositories"
        )
    }))
}
