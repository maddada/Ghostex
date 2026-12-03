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
    let policy = query_text(Program::AptCache, &["policy", "--", package])?;
    // apt-cache reads a name with `.` or `+` as a pattern too: only this package's own answer.
    if policy.lines().next().map(str::trim) != Some(&format!("{package}:")) {
        return Err("apt answered for another package".to_string());
    }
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
    if trusted_without_signature(&policy, candidate)? {
        plan.refusal = Some(format!(
            "{package} {candidate} comes from a repository apt is set to trust without checking its signature, so Ghostex won't install it for you."
        ));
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

/// apt's words for on (its `StringToBool`).
fn apt_true(value: &str) -> bool {
    matches!(
        value.trim().to_lowercase().as_str(),
        "1" | "yes" | "true" | "with" | "on" | "enable"
    )
}

/// Whether apt is set to accept what it can't authenticate. apt's keys ignore case.
fn insecure_settings() -> Result<bool, String> {
    let dump = query_text(Program::AptConfig, &["dump"])?;
    Ok(dump.lines().any(|line| {
        let mut parts = line.splitn(2, ' ');
        let (Some(key), Some(value)) = (parts.next(), parts.next()) else {
            return false;
        };
        apt_true(value.trim().trim_end_matches(';').trim_matches('"'))
            && [
                "APT::Get::AllowUnauthenticated",
                "APT::Get::force-yes",
                "Acquire::AllowInsecureRepositories",
                "Acquire::AllowDowngradeToInsecureRepositories",
            ]
            .iter()
            .any(|insecure| key.eq_ignore_ascii_case(insecure))
    }))
}

/// Whether a source that offers `candidate` (the lines under it in `policy`, apt-cache's answer)
/// is set to be trusted without a signature (`[trusted=yes]` in a `.list` line, `Trusted: yes` in
/// a `.sources` stanza). apt names each source's file itself (`apt-get indextargets`).
///
/// CDXC:Updates 2026-12-03 WHY: such a source's packages pass as authenticated: neither apt's
/// simulation nor its settings dump shows it, and `indextargets` marks a signed source and a
/// trusted one alike, so the source's own file is read (a whole file counts when any entry in it
/// is set so).
fn trusted_without_signature(policy: &str, candidate: &str) -> Result<bool, String> {
    let sources = candidate_sources(policy, candidate);
    if sources.is_empty() {
        return Err("apt named no source for the update".to_string());
    }
    let targets = query_text(
        Program::AptGet,
        &[
            "indextargets",
            "--format",
            "$(DESCRIPTION)\t$(SOURCESENTRY)",
        ],
    )?;
    for source in sources {
        let files: Vec<&str> = targets
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .filter(|(description, _)| *description == source)
            .filter_map(|(_, entry)| entry.rsplit_once(':').map(|(file, _)| file))
            .collect();
        if files.is_empty() {
            return Err("apt named no file for one of the update's sources".to_string());
        }
        if files.into_iter().any(trusts_without_signature) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The sources apt-cache's version table lists under `candidate` (`500 http://deb.debian.org/debian
/// sid/main amd64 Packages`, read as the part after the pin).
fn candidate_sources(policy: &str, candidate: &str) -> Vec<String> {
    let mut sources = Vec::new();
    let mut under = false;
    for line in policy.lines() {
        // A version line: ` *** 2.1.332-1 500` or `     2.1.332-1 500`; a source line is deeper.
        let version_line =
            line.starts_with(" *** ") || (line.starts_with("     ") && !line.starts_with("      "));
        if version_line {
            under = line.trim_start_matches(" *** ").split_whitespace().next() == Some(candidate);
            continue;
        }
        if under && line.starts_with("        ") {
            if let Some((pin, source)) = line.trim().split_once(' ') {
                if pin.parse::<i32>().is_ok() && !source.starts_with('/') {
                    sources.push(source.trim().to_string());
                }
            }
        }
    }
    sources
}

/// Whether the sources file at `path` sets an entry to be trusted without a signature.
fn trusts_without_signature(path: &str) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else {
        // A file apt reads but Ghostex can't: it can't tell.
        return true;
    };
    if path.ends_with(".sources") {
        return text.lines().any(|line| {
            line.split_once(':').is_some_and(|(key, value)| {
                key.trim().eq_ignore_ascii_case("trusted") && apt_true(value)
            })
        });
    }
    text.lines()
        .map(|line| line.split('#').next().unwrap_or_default())
        .filter_map(|line| line.split_once('[')?.1.split_once(']').map(|(o, _)| o))
        .flat_map(|options| options.split_whitespace())
        .any(|option| {
            option
                .split_once('=')
                .is_some_and(|(key, value)| key.eq_ignore_ascii_case("trusted") && apt_true(value))
        })
}
