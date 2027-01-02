//! The guide a coordinator reads, and the preview in its panel.

use super::*;

/// The guide (playbook in effect with per-section overrides applied, plus the reply format and any
/// legacy appended overrides) for an orchestrator, its version digest, its base source, and whether
/// any section override was applied.
#[cfg(test)]
fn guide_for_detailed(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
) -> Result<(String, String, PlaybookSource, bool), DomainStateError> {
    guide_for_detailed_version(
        db,
        repository,
        paths,
        project_id,
        super::v2_rollout::CoordinatorVersion::V2,
        None,
    )
}

pub(in crate::coordinators) fn panel_defaults(
    db: &Connection,
    repo: &DomainRepository<'_>,
    paths: &GxserverPaths,
    k: &SessionKey,
) -> Result<Value, DomainStateError> {
    let pid = Some(k.0.as_str()).filter(|s| !s.is_empty());
    let c = super::customize::resolve_customization(db, repo, paths, pid);
    let playbooks = Playbooks::read(db)?;
    let version = panel_version(db, k);
    let (mut base, source) = resolve_playbook(db, repo, pid)?;
    if source == PlaybookSource::Shipped && version == super::v2_rollout::CoordinatorVersion::V1 {
        base = super::role::coordinator_playbook_v1().into();
    }
    let owner = pid.and_then(|id| playbook_owner(repo, id).ok());
    let project = owner
        .as_ref()
        .and_then(|v| playbooks.project_sections(text_of(v, "projectId")));
    let (effective, _) = apply_section_overrides(&base, &playbooks.section_overrides, project);
    let (preamble, sections) = parse_playbook_sections(&effective);
    let sections: Vec<_> = sections
        .into_iter()
        .map(|s| json!({"id":s.id,"label":s.heading,"body":s.body}))
        .collect();
    let checks = super::project_checks(paths, repo, &k.0);
    let legacy_overrides = if version == super::v2_rollout::CoordinatorVersion::V1 {
        playbooks.overrides_text()
    } else {
        String::new()
    };
    Ok(
        json!({"mode":c.mode.as_str(),"workerRules":c.worker_rules,"extraRules":c.extra_rules,"customPrompt":if c.custom_coordinator_prompt.is_empty(){super::customize::MINIMAL_CUSTOM_COORDINATOR_STARTER}else{&c.custom_coordinator_prompt},"workItems":c.work_items,"inboxAndPages":c.inbox_and_pages,"autoHeal":c.auto_heal,"replyLengthCheck":checks.reply_length_check,"reminders":checks.reminders,"blockSubagents":c.block_subagents,"stepLines":true,"continueWorkers":crate::coordinators::continue_workers_after_restart(paths),"closeFinished":crate::coordinators::closes_finished_workers(paths),"sections":sections,"preamble":preamble,"overrides":legacy_overrides,"firstLine":super::role::coordinator_skill_line("")}),
    )
}

pub(super) fn guide_for_detailed_version(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
    coord_version: super::v2_rollout::CoordinatorVersion,
    key: Option<&SessionKey>,
) -> Result<(String, String, PlaybookSource, bool), DomainStateError> {
    let local = key
        .map(|k| super::control::config(db, k))
        .transpose()?
        .unwrap_or_default();
    guide_with_controls(db, repository, paths, project_id, coord_version, &local)
}
fn panel_version(db: &Connection, k: &SessionKey) -> super::v2_rollout::CoordinatorVersion {
    if k.1.is_empty() {
        super::versions::new_coordinator_generation()
    } else {
        super::v2_rollout::coordinator_version(db, k)
    }
}
pub(in crate::coordinators) fn panel_preview(
    db: &Connection,
    repo: &DomainRepository<'_>,
    paths: &GxserverPaths,
    k: &SessionKey,
    c: &super::control::Config,
) -> Result<String, DomainStateError> {
    guide_with_controls(db, repo, paths, Some(&k.0), panel_version(db, k), c).map(|result| result.0)
}
fn guide_with_controls(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
    coord_version: super::v2_rollout::CoordinatorVersion,
    local: &super::control::Config,
) -> Result<(String, String, PlaybookSource, bool), DomainStateError> {
    // CDXC:Coordinators 2026-12-12 DECISION (Q1108-Q1110):
    // When Custom Coordinator mode is active (globally for All projects or for this project),
    // return the user's custom coordinator prompt + opted-in Ghostex tools instead of the
    // shipped Ghostex playbook. Running coordinators still receive PLAYBOOK_CHANGED_NOTE on edits.
    // Read first: it moves old overrides into the Extra rules `resolve_customization` reads.
    let playbooks = Playbooks::read(db)?;
    let mut custom = super::customize::resolve_customization(db, repository, paths, project_id);
    local.customize(&mut custom);
    if custom.mode == super::customize::CoordinatorMode::Custom {
        let guide = super::customize::compose_custom_coordinator_guide(&custom);
        let version = digest(&guide);
        let source = if project_id.is_some() && !custom.inherits_mode {
            PlaybookSource::Project
        } else {
            PlaybookSource::AllProjects
        };
        return Ok((guide, version, source, false));
    }
    let (resolved_playbook, source) = resolve_playbook(db, repository, project_id)?;
    let base_playbook = if source == PlaybookSource::Shipped
        && coord_version == super::v2_rollout::CoordinatorVersion::V1
    {
        super::role::coordinator_playbook_v1().to_string()
    } else {
        resolved_playbook
    };
    let owner_id = project_id
        .filter(|id| !id.trim().is_empty())
        .and_then(|id| playbook_owner(repository, id).ok())
        .map(|owner| text_of(&owner, "projectId").to_string());
    let project_map = owner_id
        .as_deref()
        .and_then(|id| playbooks.project_sections(id));
    let (effective_playbook, has_section_override) =
        apply_section_overrides(&base_playbook, &playbooks.section_overrides, project_map);
    let mut replacements = Map::new();
    for (id, text) in &local.sections {
        replacements.insert(id.clone(), json!({"text":text,"heading":id}));
    }
    let (effective_playbook, local_override) =
        apply_section_overrides(&effective_playbook, &replacements, None);
    let has_section_override = has_section_override || local_override;
    // The overrides are the All projects Extra rules (`Playbooks::with_extra_rules`), which
    // `custom.extra_rules` already carries for v2; v1 keeps reading them as overrides.
    let mut overrides = if coord_version == super::v2_rollout::CoordinatorVersion::V2 {
        String::new()
    } else {
        playbooks.overrides_text()
    };
    if !custom.extra_rules.is_empty() && !overrides.contains(&custom.extra_rules) {
        if overrides.is_empty() {
            overrides = custom.extra_rules.clone();
        } else {
            overrides = format!("{}\n\n{}", overrides.trim_end(), custom.extra_rules);
        }
    }
    let guide =
        coordinator_guide_for_version(&effective_playbook, &overrides, paths, coord_version);
    let version = digest(&guide);
    Ok((guide, version, source, has_section_override))
}

/// The guide (playbook in effect plus the reply format) for an orchestrator, and its version.
#[cfg(test)]
pub(super) fn guide_for(
    db: &Connection,
    repository: &DomainRepository<'_>,
    paths: &GxserverPaths,
    project_id: Option<&str>,
) -> Result<(String, String, PlaybookSource), DomainStateError> {
    let (guide, version, source, _) = guide_for_detailed(db, repository, paths, project_id)?;
    Ok((guide, version, source))
}
