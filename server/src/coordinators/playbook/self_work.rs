//! Whether the user's overrides let a coordinator do work itself.

use super::*;

/// Whether `text` explicitly allows the coordinator itself to verify, test, build, or edit work
/// directly (for example in a playbook override, standing instructions, or coordinator memory).
fn text_allows_self_work(text: &str) -> bool {
    const PROHIBITIONS: [&str; 15] = [
        "never re-test",
        "never retest",
        "never verify",
        "never do coding",
        "never run builds",
        "never run tests",
        "don't verify",
        "do not verify",
        "don't run tests",
        "do not run tests",
        "never edit",
        "don't edit",
        "do not edit",
        "nicht selbst",
        "niemals selbst",
    ];
    const EXPLICIT_PHRASES: [&str; 17] = [
        "self-verify",
        "self verify",
        "self-check",
        "self check",
        "self-test",
        "self test",
        "selbst prüfen",
        "selbst pruefen",
        "selbst testen",
        "selbst verifizieren",
        "selbst bauen",
        "selbst editieren",
        "eigenständig prüfen",
        "eigenständig testen",
        "coordinator verifies",
        "coordinator tests",
        "allow self-work",
    ];
    const ACTIONS: [&str; 22] = [
        "verify",
        "verifies",
        "verification",
        "verifizieren",
        "re-test",
        "retest",
        "run tests",
        "run the tests",
        "run build",
        "run cargo",
        "run pytest",
        "run npm",
        "run bun",
        "test it",
        "tests",
        "testing",
        "testen",
        "compile",
        "edit files",
        "edit code",
        "prüf",
        "pruef",
    ];
    const SELF_ACTORS: [&str; 16] = [
        "yourself",
        "itself",
        "myself",
        "directly",
        "without a thread",
        "without starting a thread",
        "ohne thread",
        "selbst",
        "direkt",
        "eigenständig",
        "coordinator may",
        "coordinator can",
        "coordinator must",
        "coordinator should",
        "allow coordinator",
        "allow the coordinator",
    ];

    for clause in text.split(['\n', '.', '!', '?', ';']) {
        let lower = clause.trim().to_ascii_lowercase();
        if lower.is_empty() {
            continue;
        }
        if PROHIBITIONS.iter().any(|p| lower.contains(p)) {
            continue;
        }
        if EXPLICIT_PHRASES.iter().any(|p| lower.contains(p)) {
            return true;
        }
        if (lower.contains("with the user") || lower.contains("with user"))
            && !lower.contains("run ")
            && !lower.contains("test")
            && !lower.contains("edit ")
        {
            continue;
        }
        if ACTIONS.iter().any(|a| lower.contains(a))
            && SELF_ACTORS.iter().any(|s| lower.contains(s))
        {
            return true;
        }
    }
    false
}

/// Whether any section override in `map` replaces the coordinator verification/delegation guidance
/// without keeping the shipped "never re-test / never verify" prohibition.
fn section_override_allows_self_work(map: &Map<String, Value>) -> bool {
    for section_id in ["when-you-wake-up", "when-a-report-arrives"] {
        if let Some(entry) = map.get(section_id).and_then(SectionOverride::from_value) {
            let lower = entry.text.to_ascii_lowercase();
            if !lower.contains("never re-test")
                && !lower.contains("never retest")
                && !lower.contains("never verify")
            {
                return true;
            }
        }
    }
    map.values()
        .filter_map(SectionOverride::from_value)
        .any(|entry| text_allows_self_work(&entry.text))
}

/// Whether this coordinator or its project has explicitly overridden the shipped "never verify /
/// never do work yourself" rule (full custom playbook, section override on `when-you-wake-up`,
/// global overrides, standing instructions, or coordinator memory).
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// User picked `fix-all-three` on GitHub #1536 (`Q1084`): add a "Project rules win" rule to the v2
/// playbook and stop `DriftSlip::WorkedItself` from nagging coordinators whose project or
/// coordinator overrides explicitly allow self-verification or direct work.
pub fn overrides_self_work_rule(
    db: &Connection,
    repository: &DomainRepository<'_>,
    key: &SessionKey,
) -> bool {
    if let Ok((_, source)) = resolve_playbook(db, repository, Some(&key.0)) {
        if source != PlaybookSource::Shipped {
            return true;
        }
    }
    if let Ok(playbooks) = Playbooks::read(db) {
        if section_override_allows_self_work(&playbooks.section_overrides) {
            return true;
        }
        let owner_id = playbook_owner(repository, &key.0)
            .ok()
            .map(|owner| text_of(&owner, "projectId").to_string())
            .unwrap_or_else(|| key.0.clone());
        if let Some(project_map) = playbooks.project_sections(&owner_id) {
            if section_override_allows_self_work(project_map) {
                return true;
            }
        }
        if text_allows_self_work(&playbooks.overrides_text()) {
            return true;
        }
    }
    if let Ok(Some(coord)) = super::records::read_coordinator(db, &key.0, &key.1) {
        if text_allows_self_work(&coord.instructions)
            || coord
                .memory
                .iter()
                .any(|note| text_allows_self_work(&note.text))
        {
            return true;
        }
    }
    false
}
