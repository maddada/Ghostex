use super::*;

/*
One refresh pass over `cwds`. The cache lock is taken twice — to plan and to
merge — and never held while a subprocess runs. Returns the cwds whose published
status changed, which is exactly the set the caller turns into presentation
deltas.

CDXC:StateSync 2026-07-29:
`sidebar_v2_selected` is the version gate (`session_lifecycle::
read_sidebar_v2_selected`), taken as an argument so no entry point into this
module can probe without stating it. It is checked BEFORE `plan_refresh`, which
is what makes a gated-off pass truly free: no git spawn, no `gh` network call, no
delta — and no eviction either, so entries an earlier V2 stretch left behind stay
in memory (harmless: only V2 surfaces read them) and the first pass after the
user flips to V2 refreshes them normally.
*/
pub fn run_session_git_status_refresh_pass(
    cache: &Mutex<SessionGitStatusCache>,
    cwds: &[String],
    prober: &dyn SessionGitStatusProber,
    clock: &SessionGitStatusRefreshClock,
    sidebar_v2_selected: bool,
) -> Vec<String> {
    let inputs: Vec<SessionGitRefreshInput> = cwds
        .iter()
        .map(|cwd| SessionGitRefreshInput {
            cwd: cwd.clone(),
            tier: SessionGitPollTier::Working,
        })
        .collect();
    run_session_git_status_refresh_pass_with_targets(
        cache,
        &inputs,
        prober,
        clock,
        sidebar_v2_selected,
        false,
    )
}

/// Activity-tiered, stat-stamp-gated refresh pass. Computes cheap pure-Rust `.git`/worktree
/// stamps off the cache lock, skips sleeping checkouts whose git metadata is unchanged, backs off
/// idle checkouts adaptively, deduplicates probes per canonical worktree root within the pass,
/// and refreshes due PR badges without spawning `git` when git itself is unchanged.
pub fn run_session_git_status_refresh_pass_with_targets(
    cache: &Mutex<SessionGitStatusCache>,
    inputs: &[SessionGitRefreshInput],
    prober: &dyn SessionGitStatusProber,
    clock: &SessionGitStatusRefreshClock,
    sidebar_v2_selected: bool,
    use_stamp_gating: bool,
) -> Vec<String> {
    run_session_git_status_refresh_pass_for(
        cache,
        inputs,
        prober,
        clock,
        sidebar_v2_selected,
        use_stamp_gating,
        true,
    )
}

/// [`run_session_git_status_refresh_pass_with_targets`], told whether anything draws the lines
/// changed per session (`lines_shown`).
///
/// CDXC:Git 2026-12-30 DECISION:
/// User (Q4013 and Q4025, "i dont see anything about git anywhere because it doesn't matter that much,
/// agents manage it for me ... i think we can reduce git checks a lot"): Ghostex asks Git only for
/// what is on screen. Every open chat's folder was compared with its main branch about once a minute
/// while an agent worked in it, and again whenever another worktree of the repository fetched or
/// committed (they share Git's refs), 12 comparisons a minute on the user's computer. Only
/// "uncommitted changes" on a finished thread uses the lines, so without a list that draws them a
/// folder is compared once after its turn ended. Its branch is read from HEAD and stays current.
pub(super) fn run_session_git_status_refresh_pass_for(
    cache: &Mutex<SessionGitStatusCache>,
    inputs: &[SessionGitRefreshInput],
    prober: &dyn SessionGitStatusProber,
    clock: &SessionGitStatusRefreshClock,
    sidebar_v2_selected: bool,
    use_stamp_gating: bool,
    lines_shown: bool,
) -> Vec<String> {
    if !sidebar_v2_selected {
        return Vec::new();
    }

    let (effective_inputs, stamps) = if use_stamp_gating {
        prepare_stamped_inputs(inputs, lines_shown)
    } else {
        (inputs.to_vec(), None)
    };

    let targets = {
        let Ok(mut cache) = cache.lock() else {
            return Vec::new();
        };
        cache.plan_refresh_with_stamps(
            &effective_inputs,
            clock.monotonic_now_ms,
            stamps.as_ref(),
            lines_shown,
        )
    };
    if targets.is_empty() {
        return Vec::new();
    }

    let supports_pull_requests = prober.supports_pull_requests();
    let mut pull_request_budget = MAX_PULL_REQUEST_PROBES_PER_PASS;
    // Git first; the pull requests due are then asked for together (`probe_pull_requests`).
    let mut probed: Vec<(
        SessionGitStatusRefreshTarget,
        Option<SessionGitProbe>,
        PullRequestPlan,
        Option<ValidatedSessionStamp>,
    )> = Vec::with_capacity(targets.len());
    let mut wanted: Vec<(String, String)> = Vec::new();
    let mut pass_probes_by_key: HashMap<
        std::path::PathBuf,
        (Option<SessionGitProbe>, Option<ValidatedSessionStamp>),
    > = HashMap::new();

    for target in targets {
        let (probe, validated_stamp) = if target.git_due {
            if let Some(pre) = &target.pre_stamp {
                if let Some(cached) = pass_probes_by_key.get(&pre.dedup_key) {
                    cached.clone()
                } else {
                    let result = probe_and_validate(
                        prober,
                        &target.cwd,
                        target.tier,
                        &pre.layout,
                        use_stamp_gating,
                    );
                    pass_probes_by_key.insert(pre.dedup_key.clone(), result.clone());
                    result
                }
            } else {
                (prober.probe_git(&target.cwd), None)
            }
        } else {
            // PR-only refresh: reuse the last known branch/diff counts with zero git spawns.
            let reused = target
                .previous
                .as_ref()
                .and_then(|entry| entry.status.as_ref())
                .map(|status| SessionGitProbe {
                    // The branch HEAD names now, which costs no git.
                    branch: target
                        .pre_stamp
                        .as_ref()
                        .and_then(|pre| pre.head.as_ref())
                        .map_or_else(|| status.branch.clone(), |head| head.branch.clone()),
                    additions: status.additions,
                    deletions: status.deletions,
                });
            (reused, None)
        };

        let Some(probe) = probe else {
            probed.push((target, None, PullRequestPlan::Unknown, validated_stamp));
            continue;
        };
        let previous_status = target
            .previous
            .as_ref()
            .and_then(|entry| entry.status.as_ref());
        let previous_branch = previous_status.and_then(|status| status.branch.as_deref());
        let previous_pull_request = previous_status.and_then(|status| status.pull_request.clone());
        let previous_pull_request_probed_at_ms = target
            .previous
            .as_ref()
            .and_then(|entry| entry.pull_request_probed_at_ms);

        let mut plan = PullRequestPlan::Unknown;
        if supports_pull_requests {
            if let Some(branch) = probe.branch.as_deref() {
                /*
                A PR answer survives several git passes, but only while the
                branch it was asked about is still checked out. A branch switch
                (or a rename) invalidates it immediately instead of showing the
                old branch's PR badge against new work.
                */
                let is_reusable = previous_branch == Some(branch)
                    && previous_pull_request_probed_at_ms.is_some_and(|probed_at_ms| {
                        clock.monotonic_now_ms - probed_at_ms < PULL_REQUEST_TTL_MS
                    });
                if is_reusable {
                    plan = PullRequestPlan::Kept(
                        previous_pull_request.clone(),
                        previous_pull_request_probed_at_ms,
                    );
                } else if pull_request_budget > 0 {
                    pull_request_budget -= 1;
                    plan = PullRequestPlan::Asked(wanted.len());
                    wanted.push((target.cwd.clone(), branch.to_string()));
                } else if previous_branch == Some(branch) {
                    // Out of network budget: keep the last answer AND its stamp,
                    // so the next pass still sees it as due.
                    plan = PullRequestPlan::Kept(
                        previous_pull_request.clone(),
                        previous_pull_request_probed_at_ms,
                    );
                }
            }
        }
        probed.push((target, Some(probe), plan, validated_stamp));
    }
    let mut answers = if wanted.is_empty() {
        Vec::new()
    } else {
        prober.probe_pull_requests(&wanted)
    };
    answers.resize(wanted.len(), None);

    let mut results = Vec::with_capacity(probed.len());
    for (target, probe, plan, validated_stamp) in probed {
        let Some(probe) = probe else {
            results.push((
                target.cwd,
                SessionGitStatusEntry {
                    git_probed_at_ms: clock.monotonic_now_ms,
                    pull_request_probed_at_ms: None,
                    status: None,
                    unchanged_streak: 0,
                    last_git_meta_stamp: None,
                    last_repo_stamp: None,
                    last_walked_all: false,
                    last_invalidation_gen: 0,
                    slept_since_git_probe: target.tier == SessionGitPollTier::Sleeping,
                    last_head: None,
                    worked_since_git_probe: false,
                },
            ));
            continue;
        };
        let (pull_request, pull_request_probed_at_ms) = match plan {
            PullRequestPlan::Unknown => (None, None),
            PullRequestPlan::Kept(pull_request, probed_at_ms) => (pull_request, probed_at_ms),
            PullRequestPlan::Asked(index) => (answers[index].take(), Some(clock.monotonic_now_ms)),
        };

        let previous = target.previous.as_ref();
        let (last_head, worked_since_git_probe) = if target.git_due {
            let head = target.pre_stamp.as_ref().and_then(|pre| pre.head.clone());
            // An answer that files changed under, or that reused half a read, is asked for again.
            let whole = validated_stamp.as_ref().is_none_or(|stamp| stamp.validated);
            (head, target.tier == SessionGitPollTier::Working || !whole)
        } else {
            (
                previous.and_then(|entry| entry.last_head.clone()),
                previous.is_some_and(|entry| entry.worked_since_git_probe),
            )
        };
        let (
            git_probed_at_ms,
            unchanged_streak,
            last_git_meta_stamp,
            last_repo_stamp,
            last_walked_all,
            last_invalidation_gen,
            slept_since_git_probe,
            updated_at,
        ) = if target.git_due {
            let stamp_valid = validated_stamp.as_ref().is_none_or(|s| s.validated);
            let next_streak = match &target.previous {
                Some(prev) if prev.status.is_some() && !target.stamp_changed && stamp_valid => {
                    prev.unchanged_streak.saturating_add(1)
                }
                _ => 0,
            };
            (
                clock.monotonic_now_ms,
                next_streak,
                validated_stamp.as_ref().and_then(|s| s.git_meta),
                validated_stamp.as_ref().and_then(|s| s.full_stamp),
                validated_stamp.as_ref().is_some_and(|s| s.walked_all),
                validated_stamp.as_ref().map_or(0, |s| s.invalidation_gen),
                target.tier == SessionGitPollTier::Sleeping,
                clock.now_iso.clone(),
            )
        } else {
            let prev = target.previous.as_ref();
            (
                prev.map_or(clock.monotonic_now_ms, |p| p.git_probed_at_ms),
                prev.map_or(0, |p| p.unchanged_streak),
                prev.and_then(|p| p.last_git_meta_stamp),
                prev.and_then(|p| p.last_repo_stamp),
                prev.is_some_and(|p| p.last_walked_all),
                prev.map_or(0, |p| p.last_invalidation_gen),
                prev.is_some_and(|p| p.slept_since_git_probe)
                    || target.tier == SessionGitPollTier::Sleeping,
                prev.and_then(|p| p.status.as_ref())
                    .map_or_else(|| clock.now_iso.clone(), |s| s.updated_at.clone()),
            )
        };

        results.push((
            target.cwd,
            SessionGitStatusEntry {
                git_probed_at_ms,
                pull_request_probed_at_ms,
                status: Some(SessionGitStatus {
                    branch: probe.branch,
                    additions: probe.additions,
                    deletions: probe.deletions,
                    pull_request,
                    updated_at,
                }),
                unchanged_streak,
                last_git_meta_stamp,
                last_repo_stamp,
                last_walked_all,
                last_invalidation_gen,
                slept_since_git_probe,
                last_head,
                worked_since_git_probe,
            },
        ));
    }

    let Ok(mut cache) = cache.lock() else {
        return Vec::new();
    };
    cache.apply_refresh(results)
}

#[derive(Clone, Debug)]
struct ValidatedSessionStamp {
    git_meta: Option<u64>,
    full_stamp: Option<u64>,
    walked_all: bool,
    invalidation_gen: u64,
    validated: bool,
}

/// Runs `prober.probe_git` bracketed by pre- and post-probe repository stamps so an external
/// checkout, edit, or invalidation overlapping the probe never gets stamped as already reflected.
fn probe_and_validate(
    prober: &dyn SessionGitStatusProber,
    cwd: &str,
    tier: SessionGitPollTier,
    layout: &git_stamp::RepoLayout,
    use_stamp_gating: bool,
) -> (Option<SessionGitProbe>, Option<ValidatedSessionStamp>) {
    if !use_stamp_gating {
        return (prober.probe_git(cwd), None);
    }
    if tier == SessionGitPollTier::Sleeping {
        let pre_inv_gen = git_stamp::invalidation_generation(layout);
        let pre_meta = git_stamp::compute_git_meta_stamp(layout);
        let Some((probe, reused_partial)) = prober.probe_git_with_meta(cwd) else {
            return (
                None,
                Some(ValidatedSessionStamp {
                    git_meta: None,
                    full_stamp: None,
                    walked_all: false,
                    invalidation_gen: pre_inv_gen,
                    validated: false,
                }),
            );
        };
        let validated = !reused_partial
            && git_stamp::invalidation_generation(layout) == pre_inv_gen
            && git_stamp::compute_git_meta_stamp(layout) == pre_meta;
        let stamp = if validated {
            ValidatedSessionStamp {
                git_meta: Some(pre_meta),
                full_stamp: None,
                walked_all: false,
                invalidation_gen: pre_inv_gen,
                validated: true,
            }
        } else {
            ValidatedSessionStamp {
                git_meta: None,
                full_stamp: None,
                walked_all: false,
                invalidation_gen: pre_inv_gen,
                validated: false,
            }
        };
        return (Some(probe), Some(stamp));
    }
    let pre = git_stamp::capture_pre_read_stamp(layout);
    let Some((probe, reused_partial)) = prober.probe_git_with_meta(cwd) else {
        return (None, None);
    };
    if reused_partial {
        return (
            Some(probe),
            Some(ValidatedSessionStamp {
                git_meta: None,
                full_stamp: None,
                walked_all: false,
                invalidation_gen: pre.invalidation_gen,
                validated: false,
            }),
        );
    }
    let latest_paths = git_stamp::known_dirty_paths(&layout.worktree_root);
    let stamp = match git_stamp::validate_post_read_stamp(layout, &pre, Some(latest_paths)) {
        Some((validated_stamp, _)) => ValidatedSessionStamp {
            git_meta: Some(validated_stamp.git_meta),
            full_stamp: Some(validated_stamp.full),
            walked_all: validated_stamp.walked_all,
            invalidation_gen: pre.invalidation_gen,
            validated: true,
        },
        None => ValidatedSessionStamp {
            git_meta: None,
            full_stamp: None,
            walked_all: false,
            invalidation_gen: pre.invalidation_gen,
            validated: false,
        },
    };
    (Some(probe), Some(stamp))
}

fn prepare_stamped_inputs(
    inputs: &[SessionGitRefreshInput],
    lines_shown: bool,
) -> (
    Vec<SessionGitRefreshInput>,
    Option<HashMap<String, CwdStampState>>,
) {
    let mut merged: Vec<(String, SessionGitPollTier)> = Vec::new();
    let mut index_by_cwd: HashMap<String, usize> = HashMap::new();
    for input in inputs {
        let cwd = input.cwd.trim();
        if cwd.is_empty() {
            continue;
        }
        if let Some(&idx) = index_by_cwd.get(cwd) {
            if input.tier > merged[idx].1 {
                merged[idx].1 = input.tier;
            }
        } else {
            index_by_cwd.insert(cwd.to_string(), merged.len());
            merged.push((cwd.to_string(), input.tier));
        }
    }

    // Deduplicate canonical worktree root stamps across cwds in the same pass while keeping each
    // cwd's own canonical dedup key so nested subdirectories preserve `diff.relative=true`.
    let mut layout_by_cwd: Vec<(String, SessionGitPollTier, git_stamp::RepoLayoutProbe)> =
        Vec::with_capacity(merged.len());
    let mut tier_by_root: HashMap<std::path::PathBuf, SessionGitPollTier> = HashMap::new();
    for (cwd, mut tier) in merged {
        let probe = git_stamp::probe_repo_layout(std::path::Path::new(&cwd));
        if let git_stamp::RepoLayoutProbe::Found(layout) = &probe {
            // A turn that just ended counts as work only where the lines are drawn: elsewhere its
            // end is what the one comparison waits for.
            let working = if lines_shown {
                git_stamp::repo_has_working_session(&layout.worktree_root)
            } else {
                git_stamp::repo_has_working_agent(&layout.worktree_root)
            };
            if working {
                tier = SessionGitPollTier::Working;
            }
            tier_by_root
                .entry(layout.worktree_root.clone())
                .and_modify(|existing| {
                    if tier > *existing {
                        *existing = tier;
                    }
                })
                .or_insert(tier);
        }
        layout_by_cwd.push((cwd, tier, probe));
    }

    let mut snap_by_root: HashMap<std::path::PathBuf, (u64, Option<u64>, bool, u64)> =
        HashMap::new();
    let mut stamps: HashMap<String, CwdStampState> = HashMap::with_capacity(layout_by_cwd.len());
    let mut effective_inputs: Vec<SessionGitRefreshInput> = Vec::with_capacity(layout_by_cwd.len());

    for (cwd, tier, probe) in layout_by_cwd {
        match probe {
            git_stamp::RepoLayoutProbe::NotARepo => {
                stamps.insert(cwd.clone(), CwdStampState::NotARepo);
                effective_inputs.push(SessionGitRefreshInput { cwd, tier });
            }
            git_stamp::RepoLayoutProbe::Unsupported => {
                stamps.insert(cwd.clone(), CwdStampState::Unsupported);
                effective_inputs.push(SessionGitRefreshInput { cwd, tier });
            }
            git_stamp::RepoLayoutProbe::Found(layout) => {
                let effective_tier = tier_by_root
                    .get(&layout.worktree_root)
                    .copied()
                    .unwrap_or(tier);
                let (git_meta, full_stamp, walked_all, invalidation_gen) = *snap_by_root
                    .entry(layout.worktree_root.clone())
                    .or_insert_with(|| {
                        if effective_tier == SessionGitPollTier::Sleeping || !lines_shown {
                            (
                                git_stamp::compute_git_meta_stamp(&layout),
                                None,
                                false,
                                git_stamp::invalidation_generation(&layout),
                            )
                        } else {
                            let pre = git_stamp::capture_pre_read_stamp(&layout);
                            (
                                pre.stamp.git_meta,
                                Some(pre.stamp.full),
                                pre.stamp.walked_all,
                                pre.invalidation_gen,
                            )
                        }
                    });
                let dedup_key = git_stamp::canonical_path_buf(std::path::Path::new(&cwd));
                let head = git_stamp::read_head_info(&layout);
                stamps.insert(
                    cwd.clone(),
                    CwdStampState::Supported(CwdStampSnapshot {
                        layout,
                        dedup_key,
                        git_meta,
                        full_stamp,
                        walked_all,
                        invalidation_gen,
                        head,
                    }),
                );
                effective_inputs.push(SessionGitRefreshInput {
                    cwd,
                    tier: effective_tier,
                });
            }
        }
    }

    (effective_inputs, Some(stamps))
}

/// What a pass does about one checkout's pull request.
enum PullRequestPlan {
    /// No answer: no `gh`, no branch, or a new branch past the budget.
    Unknown,
    /// The last answer and its stamp, still good (or kept while out of budget).
    Kept(Option<SessionPullRequest>, Option<i64>),
    /// Asked this pass, at this index of the wanted list.
    Asked(usize),
}

// ---------------------------------------------------------------------------
// process-wide cache
// ---------------------------------------------------------------------------

fn session_git_status_cache() -> &'static Mutex<SessionGitStatusCache> {
    static CACHE: OnceLock<Mutex<SessionGitStatusCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(SessionGitStatusCache::default()))
}

pub(super) fn monotonic_now_ms() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as i64
}

pub(super) fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

/// Runs one pass against the process-wide cache with the real git/`gh` prober.
/// Blocking: callers must be on a blocking worker, never on a request path.
/// `sidebar_v2_selected` must come from `session_lifecycle::
/// read_sidebar_v2_selected`, resolved once per pass — see the gate note on
/// `run_session_git_status_refresh_pass`.
pub fn refresh_session_git_status_cache(cwds: &[String], sidebar_v2_selected: bool) -> Vec<String> {
    run_session_git_status_refresh_pass(
        session_git_status_cache(),
        cwds,
        &SystemSessionGitStatusProber,
        &SessionGitStatusRefreshClock {
            monotonic_now_ms: monotonic_now_ms(),
            now_iso: now_iso(),
        },
        sidebar_v2_selected,
    )
}

/// Activity-tiered, stat-stamp-gated background pass against the process-wide cache.
pub fn refresh_session_git_status_cache_with_targets(
    inputs: &[SessionGitRefreshInput],
    sidebar_v2_selected: bool,
    lines_shown: bool,
) -> Vec<String> {
    run_session_git_status_refresh_pass_for(
        session_git_status_cache(),
        inputs,
        &SystemSessionGitStatusProber,
        &SessionGitStatusRefreshClock {
            monotonic_now_ms: monotonic_now_ms(),
            now_iso: now_iso(),
        },
        sidebar_v2_selected,
        true,
        lines_shown,
    )
}

/// Read-only cache lookup. Never probes, so it is safe on the request path.
pub fn cached_session_git_status(cwd: &str) -> Option<SessionGitStatus> {
    let cwd = cwd.trim();
    if cwd.is_empty() {
        return None;
    }
    session_git_status_cache().lock().ok()?.get(cwd)
}

/// The published `gitStatus` object for a session cwd, or `None` when the cwd is
/// unknown to the cache or is not a git worktree.
pub fn published_session_git_status(cwd: &str) -> Option<Value> {
    cached_session_git_status(cwd).map(|status| status.to_presentation_value())
}

/// The session cwd used as the cache key everywhere (presentation, the refresh
/// pass, and the lifecycle sweep must agree on it exactly).
pub fn session_cwd_key(session: &Value) -> Option<String> {
    session
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|cwd| !cwd.is_empty())
        .map(str::to_string)
}

/*
CDXC:Git 2026-07-30 (effective cwd):
A session row's git state lives in the directory the session actually RUNS in,
and that is not always `session.cwd`. Agent sessions are created without a cwd on
purpose — they run in their project's path — so `zmx.rs` and `agents.rs` resolve
`session.cwd` else `project.path` at every launch site. The git-status subsystem
was the only place reading `session.cwd` raw, which is why agent cards never
carried a branch: the probe set skipped them and presentation had nothing to
attach.

This is the one resolver for that rule, so the probe pass, presentation, and the
auto-settle sweep cannot drift apart. What gets PUBLISHED as `session.cwd` is
deliberately unchanged (Sidebar V2 reads it to tell a managed worktree checkout
apart from a project-root session), and nothing persists `project.path` into the
session row: that would go stale the moment a project moves and would not heal
the rows that already exist.

Note the project's OWN `path` is used, not the worktree family root: a worktree
project is a different checkout on a different branch, so its sessions must probe
the worktree, not the parent.
*/
pub fn effective_session_git_cwd(session: &Value, project: Option<&Value>) -> Option<String> {
    session_cwd_key(session).or_else(|| project.and_then(project_path_key))
}

/// The project path a session with no `cwd` of its own falls back to.
fn project_path_key(project: &Value) -> Option<String> {
    project
        .get("path")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_string)
}

/// What the auto-settle sweep sees for one session. Anything short of a definite
/// merged/closed pull request is `Unknown` and settles nothing. Takes the
/// session's project so a project-root session resolves the same cwd the probe
/// pass used (see `effective_session_git_cwd`); `None` means the caller could not
/// resolve one, which simply leaves a cwd-less session `Unknown`.
pub fn session_pull_request_disposition(
    session: &Value,
    project: Option<&Value>,
) -> PullRequestDisposition {
    let Some(cwd) = effective_session_git_cwd(session, project) else {
        return PullRequestDisposition::Unknown;
    };
    match cached_session_git_status(&cwd) {
        Some(status) => status.pull_request_disposition(),
        None => PullRequestDisposition::Unknown,
    }
}

#[cfg(test)]
pub fn set_cached_session_git_status_for_test(cwd: &str, status: Option<SessionGitStatus>) {
    if let Ok(mut cache) = session_git_status_cache().lock() {
        cache.set(cwd, status, monotonic_now_ms());
    }
}
