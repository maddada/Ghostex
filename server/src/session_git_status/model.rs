use super::*;

/// Background refresh cadence, in seconds. Matches the git TTL: a pass that runs
/// on the same clock as the TTL re-probes every live cwd once per minute.
pub const SESSION_GIT_STATUS_REFRESH_INTERVAL_SECONDS: u64 = 60;

/// How long a successful git probe stays authoritative for an actively working session.
pub const GIT_STATUS_TTL_MS: i64 = 60_000;

/// Adaptive backoff intervals (in ms) for idle running sessions whose repository stat-stamp
/// has not changed (2m -> 4m -> 5m).
pub const IDLE_GIT_STATUS_BACKOFF_MS: &[i64] = &[120_000, 240_000, 300_000];

/// Safety re-verification interval (in ms) when the pure-Rust stat-stamp covered every
/// non-build file in the repository and detected zero changes.
pub const COMPLETE_STAMP_IDLE_TTL_MS: i64 = 300_000;

/// Non-repository cwds are re-checked far less often than repositories.
pub const NON_REPOSITORY_STATUS_TTL_MS: i64 = 5 * 60_000;

/// How long a `gh pr view` answer stays authoritative. A PR's state changes on
/// human timescales and the call costs a network round trip, so it outlives
/// several git passes; a branch change invalidates it immediately.
pub const PULL_REQUEST_TTL_MS: i64 = 5 * 60_000;

/// How long the "is `gh` installed and authed" answer is reused.
pub const GH_AVAILABILITY_TTL: Duration = Duration::from_secs(5 * 60);

/// Upper bound on git probes in one pass. A machine with a hundred sessions
/// spread over a hundred checkouts spreads the work over passes instead of
/// spending a minute of a blocking worker in one go; the oldest entries go first.
pub const MAX_GIT_PROBES_PER_PASS: usize = 24;

/// Upper bound on `gh` calls in one pass. These are network round trips, so they
/// are rationed harder than the local git commands.
pub const MAX_PULL_REQUEST_PROBES_PER_PASS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PullRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

impl PullRequestState {
    pub fn as_wire(&self) -> &'static str {
        match self {
            PullRequestState::Open => "open",
            PullRequestState::Draft => "draft",
            PullRequestState::Merged => "merged",
            PullRequestState::Closed => "closed",
        }
    }

    pub fn disposition(&self) -> PullRequestDisposition {
        match self {
            PullRequestState::Open | PullRequestState::Draft => PullRequestDisposition::Open,
            PullRequestState::Merged | PullRequestState::Closed => PullRequestDisposition::Finished,
        }
    }
}

/*
The coarse view the auto-settle sweep needs. `Unknown` covers everything that is
not a definite answer — no `gh`, no repository, a branch with no PR, a cwd that
has not been probed yet — and never settles anything on its own.
*/
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PullRequestDisposition {
    #[default]
    Unknown,
    Open,
    Finished,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionPullRequest {
    pub number: i64,
    pub state: PullRequestState,
    pub url: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGitStatus {
    /// `None` when the checkout is detached; published as an explicit `null`.
    pub branch: Option<String>,
    pub additions: i64,
    pub deletions: i64,
    pub pull_request: Option<SessionPullRequest>,
    /// Probe time, RFC3339. Wall-clock, unlike the cache's monotonic stamps.
    pub updated_at: String,
}

impl SessionGitStatus {
    /// The published wire object. `branch` is a required nullable key; the PR
    /// keys exist only when a pull request was actually found.
    pub fn to_presentation_value(&self) -> Value {
        let mut output = Map::new();
        output.insert(
            "branch".to_string(),
            match &self.branch {
                Some(branch) => Value::String(branch.clone()),
                None => Value::Null,
            },
        );
        output.insert("additions".to_string(), json!(self.additions));
        output.insert("deletions".to_string(), json!(self.deletions));
        if let Some(pull_request) = &self.pull_request {
            output.insert("prNumber".to_string(), json!(pull_request.number));
            output.insert(
                "prState".to_string(),
                Value::String(pull_request.state.as_wire().to_string()),
            );
            if let Some(url) = &pull_request.url {
                output.insert("prUrl".to_string(), Value::String(url.clone()));
            }
        }
        output.insert(
            "updatedAt".to_string(),
            Value::String(self.updated_at.clone()),
        );
        Value::Object(output)
    }

    pub fn pull_request_disposition(&self) -> PullRequestDisposition {
        match &self.pull_request {
            Some(pull_request) => pull_request.state.disposition(),
            None => PullRequestDisposition::Unknown,
        }
    }
}

/// One raw git answer for a cwd, before caching or PR enrichment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGitProbe {
    pub branch: Option<String>,
    pub additions: i64,
    pub deletions: i64,
}

/*
The probe surface, injected so the cache's TTL/budget/delta rules are testable
without spawning git or reaching the network.
*/
pub trait SessionGitStatusProber {
    /// Resolved once per pass: `gh` missing or unauthed means no PR fields at all.
    fn supports_pull_requests(&self) -> bool;
    /// `None` when the cwd is not inside a git worktree (or git is unusable).
    fn probe_git(&self, cwd: &str) -> Option<SessionGitProbe>;
    /// Same as [`Self::probe_git`], plus whether the answer reused a short-lived partial-walk
    /// (`!walked_all`) shared worktree fact whose lifetime must not be extended by outer caches.
    fn probe_git_with_meta(&self, cwd: &str) -> Option<(SessionGitProbe, bool)> {
        self.probe_git(cwd).map(|probe| (probe, false))
    }
    fn probe_pull_request(&self, cwd: &str, branch: &str) -> Option<SessionPullRequest>;
    /// The pull request of each `(cwd, branch)`, in order. The real prober reads a repo's
    /// branches in one call (`pull_request_batch.rs`).
    fn probe_pull_requests(&self, wanted: &[(String, String)]) -> Vec<Option<SessionPullRequest>> {
        wanted
            .iter()
            .map(|(cwd, branch)| self.probe_pull_request(cwd, branch))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct SessionGitStatusRefreshClock {
    /// Monotonic milliseconds; only differences matter.
    pub monotonic_now_ms: i64,
    /// Wall-clock RFC3339 stamped onto every freshly probed status.
    pub now_iso: String,
}

/// Polling priority tier derived from the highest activity of any session pointing at a cwd.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum SessionGitPollTier {
    /// Sleeping session (no live process): probed once when uncached, then skipped until woken,
    /// explicitly invalidated, or `.git` metadata changes on disk.
    Sleeping,
    /// Running session with no actively working agent: backs off adaptively while unchanged.
    Idle,
    /// Running session with an actively working agent (or legacy callers without tier hints).
    #[default]
    Working,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionGitRefreshInput {
    pub cwd: String,
    pub tier: SessionGitPollTier,
}

#[derive(Clone, Debug)]
pub(super) struct CwdStampSnapshot {
    pub(super) layout: git_stamp::RepoLayout,
    /// Canonicalized `cwd` used to deduplicate probes within a pass without collapsing a nested
    /// subdirectory onto its worktree root (preserving `diff.relative=true`).
    pub(super) dedup_key: std::path::PathBuf,
    pub(super) git_meta: u64,
    pub(super) full_stamp: Option<u64>,
    pub(super) walked_all: bool,
    pub(super) invalidation_gen: u64,
    /// What HEAD names, read without git; `None` when it can't be (reftable).
    pub(super) head: Option<git_stamp::HeadInfo>,
}

#[derive(Clone, Debug)]
pub(super) enum CwdStampState {
    Supported(CwdStampSnapshot),
    NotARepo,
    Unsupported,
}

pub(super) fn idle_git_backoff_ms(unchanged_streak: u32, walked_all: bool) -> i64 {
    if walked_all {
        return COMPLETE_STAMP_IDLE_TTL_MS;
    }
    let idx = (unchanged_streak as usize).min(IDLE_GIT_STATUS_BACKOFF_MS.len() - 1);
    IDLE_GIT_STATUS_BACKOFF_MS[idx]
}

#[derive(Clone, Debug)]
pub(super) struct SessionGitStatusEntry {
    pub(super) git_probed_at_ms: i64,
    /// `None` when this entry has never had a `gh` answer (no `gh`, detached
    /// HEAD, or the pass ran out of PR budget before reaching it).
    pub(super) pull_request_probed_at_ms: Option<i64>,
    /// `None` is the negative entry: probed, and not a git worktree.
    pub(super) status: Option<SessionGitStatus>,
    /// Consecutive unchanged background probes used for adaptive idle backoff.
    pub(super) unchanged_streak: u32,
    pub(super) last_git_meta_stamp: Option<u64>,
    pub(super) last_repo_stamp: Option<u64>,
    pub(super) last_walked_all: bool,
    pub(super) last_invalidation_gen: u64,
    /// Set whenever the planner observes this entry in `Sleeping` (even if no probe runs) and
    /// cleared only when a non-sleeping Git probe completes, so waking within idle backoff always
    /// triggers a fresh Git probe.
    pub(super) slept_since_git_probe: bool,
    /// What HEAD named when git was last asked.
    pub(super) last_head: Option<git_stamp::HeadInfo>,
    /// An agent worked here since git was last asked, or its answer wasn't whole.
    pub(super) worked_since_git_probe: bool,
}

#[derive(Debug)]
pub(super) struct SessionGitStatusRefreshTarget {
    pub(super) cwd: String,
    pub(super) tier: SessionGitPollTier,
    /// `false` when only the pull-request badge TTL expired on an otherwise unchanged/sleeping
    /// checkout, so the pass reuses the cached branch/diff counts with zero `git` spawns.
    pub(super) git_due: bool,
    pub(super) stamp_changed: bool,
    pub(super) pre_stamp: Option<CwdStampSnapshot>,
    pub(super) previous: Option<SessionGitStatusEntry>,
}

#[derive(Default)]
pub struct SessionGitStatusCache {
    entries: HashMap<String, SessionGitStatusEntry>,
}

impl SessionGitStatusCache {
    pub fn get(&self, cwd: &str) -> Option<SessionGitStatus> {
        self.entries.get(cwd).and_then(|entry| entry.status.clone())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Seeds an entry directly. Only the refresh pass and tests should use this.
    pub fn set(&mut self, cwd: &str, status: Option<SessionGitStatus>, monotonic_now_ms: i64) {
        self.entries.insert(
            cwd.to_string(),
            SessionGitStatusEntry {
                git_probed_at_ms: monotonic_now_ms,
                pull_request_probed_at_ms: status
                    .as_ref()
                    .and_then(|status| status.pull_request.as_ref())
                    .map(|_| monotonic_now_ms),
                status,
                unchanged_streak: 0,
                last_git_meta_stamp: None,
                last_repo_stamp: None,
                last_walked_all: false,
                last_invalidation_gen: 0,
                slept_since_git_probe: false,
                last_head: None,
                worked_since_git_probe: false,
            },
        );
    }

    /*
    Phase one of a pass: drop cwds no live session points at any more, then pick
    the stale ones, oldest first, up to the per-pass budget. Everything the
    prober needs is copied out so the pass can spawn git with the lock RELEASED —
    presentation reads this cache and must never wait on a subprocess.
    */
    pub(super) fn plan_refresh_with_stamps(
        &mut self,
        inputs: &[SessionGitRefreshInput],
        monotonic_now_ms: i64,
        stamps: Option<&HashMap<String, CwdStampState>>,
        lines_shown: bool,
    ) -> Vec<SessionGitStatusRefreshTarget> {
        let mut wanted: Vec<String> = Vec::new();
        let mut tiers: HashMap<String, SessionGitPollTier> = HashMap::new();
        for input in inputs {
            let cwd = input.cwd.trim();
            if cwd.is_empty() {
                continue;
            }
            match tiers.get_mut(cwd) {
                Some(existing) => {
                    if input.tier > *existing {
                        *existing = input.tier;
                    }
                }
                None => {
                    tiers.insert(cwd.to_string(), input.tier);
                    wanted.push(cwd.to_string());
                }
            }
        }
        self.entries.retain(|cwd, _| tiers.contains_key(cwd));

        let mut git_stale: Vec<(
            i64,
            String,
            SessionGitPollTier,
            bool,
            Option<CwdStampSnapshot>,
        )> = Vec::new();
        let mut pr_only_stale: Vec<(i64, String, SessionGitPollTier, Option<CwdStampSnapshot>)> =
            Vec::new();

        for cwd in wanted {
            let tier = tiers
                .get(&cwd)
                .copied()
                .unwrap_or(SessionGitPollTier::Working);
            let stamp_state = stamps.and_then(|map| map.get(&cwd));
            let snap_opt = match stamp_state {
                Some(CwdStampState::Supported(snap)) => Some(snap.clone()),
                _ => None,
            };

            match self.entries.get_mut(&cwd) {
                None => {
                    git_stale.push((i64::MIN, cwd, tier, true, snap_opt));
                }
                Some(entry) => {
                    if tier == SessionGitPollTier::Sleeping {
                        entry.slept_since_git_probe = true;
                    }
                    if tier == SessionGitPollTier::Working {
                        entry.worked_since_git_probe = true;
                    }
                    let Some(stamps_map) = stamps else {
                        let ttl = if entry.status.is_some() {
                            GIT_STATUS_TTL_MS
                        } else {
                            NON_REPOSITORY_STATUS_TTL_MS
                        };
                        if monotonic_now_ms - entry.git_probed_at_ms >= ttl {
                            git_stale.push((entry.git_probed_at_ms, cwd, tier, false, None));
                        }
                        continue;
                    };
                    let state = stamps_map.get(&cwd).unwrap_or(&CwdStampState::NotARepo);
                    match state {
                        CwdStampState::Unsupported => {
                            let ttl = if entry.status.is_some() {
                                GIT_STATUS_TTL_MS
                            } else {
                                NON_REPOSITORY_STATUS_TTL_MS
                            };
                            if monotonic_now_ms - entry.git_probed_at_ms >= ttl {
                                git_stale.push((entry.git_probed_at_ms, cwd, tier, false, None));
                            } else if entry
                                .status
                                .as_ref()
                                .and_then(|s| s.branch.as_deref())
                                .is_some()
                                && entry.pull_request_probed_at_ms.is_none_or(|probed_at_ms| {
                                    monotonic_now_ms - probed_at_ms >= PULL_REQUEST_TTL_MS
                                })
                            {
                                pr_only_stale.push((
                                    entry.pull_request_probed_at_ms.unwrap_or(i64::MIN),
                                    cwd,
                                    tier,
                                    None,
                                ));
                            }
                            continue;
                        }
                        CwdStampState::NotARepo => {
                            if entry.status.is_some() {
                                // Directory or `.git` vanished since last probe.
                                git_stale.push((entry.git_probed_at_ms, cwd, tier, true, None));
                            } else if monotonic_now_ms - entry.git_probed_at_ms
                                >= NON_REPOSITORY_STATUS_TTL_MS
                            {
                                git_stale.push((entry.git_probed_at_ms, cwd, tier, false, None));
                            }
                            continue;
                        }
                        CwdStampState::Supported(snap) => {
                            if entry.status.is_none() {
                                // A `.git` directory appeared in a previously non-repo cwd.
                                git_stale.push((
                                    entry.git_probed_at_ms,
                                    cwd,
                                    tier,
                                    true,
                                    Some(snap.clone()),
                                ));
                                continue;
                            }

                            let invalidation_changed =
                                snap.invalidation_gen != entry.last_invalidation_gen;
                            let git_meta_changed = entry.last_git_meta_stamp != Some(snap.git_meta);
                            let full_stamp_changed = snap.full_stamp.is_some()
                                && entry.last_repo_stamp != snap.full_stamp;
                            let woke_from_sleep =
                                tier != SessionGitPollTier::Sleeping && entry.slept_since_git_probe;
                            let stamp_changed =
                                invalidation_changed || git_meta_changed || full_stamp_changed;

                            let git_due = match tier {
                                // No list draws the lines: they only tell a finished thread that
                                // still has changes, so they are counted once its turn has ended
                                // (or a Git action ran, or HEAD moved while nobody worked).
                                SessionGitPollTier::Working if !lines_shown => false,
                                _ if !lines_shown => {
                                    invalidation_changed
                                        || entry.worked_since_git_probe
                                        || entry.last_head != snap.head
                                        // HEAD can't be read here (reftable): its files' stamp.
                                        || (snap.head.is_none() && git_meta_changed)
                                }
                                SessionGitPollTier::Sleeping => {
                                    invalidation_changed || git_meta_changed
                                }
                                SessionGitPollTier::Idle => {
                                    if stamp_changed || woke_from_sleep {
                                        true
                                    } else {
                                        let ttl = idle_git_backoff_ms(
                                            entry.unchanged_streak,
                                            snap.walked_all || entry.last_walked_all,
                                        );
                                        monotonic_now_ms - entry.git_probed_at_ms >= ttl
                                    }
                                }
                                SessionGitPollTier::Working => {
                                    if stamp_changed || woke_from_sleep {
                                        true
                                    } else if snap.walked_all {
                                        monotonic_now_ms - entry.git_probed_at_ms
                                            >= COMPLETE_STAMP_IDLE_TTL_MS
                                    } else {
                                        monotonic_now_ms - entry.git_probed_at_ms
                                            >= GIT_STATUS_TTL_MS
                                    }
                                }
                            };

                            if git_due {
                                git_stale.push((
                                    entry.git_probed_at_ms,
                                    cwd,
                                    tier,
                                    stamp_changed,
                                    Some(snap.clone()),
                                ));
                            } else if snap.head.as_ref().is_some_and(|head| {
                                entry
                                    .status
                                    .as_ref()
                                    .is_some_and(|s| s.branch != head.branch)
                            }) {
                                // Another branch while an agent works: its name and its pull
                                // request, without counting lines.
                                pr_only_stale.push((i64::MIN, cwd, tier, Some(snap.clone())));
                            } else if entry
                                .status
                                .as_ref()
                                .and_then(|s| s.branch.as_deref())
                                .is_some()
                                && entry.pull_request_probed_at_ms.is_none_or(|probed_at_ms| {
                                    monotonic_now_ms - probed_at_ms >= PULL_REQUEST_TTL_MS
                                })
                            {
                                pr_only_stale.push((
                                    entry.pull_request_probed_at_ms.unwrap_or(i64::MIN),
                                    cwd,
                                    tier,
                                    Some(snap.clone()),
                                ));
                            }
                        }
                    }
                }
            }
        }

        git_stale.sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));
        pr_only_stale
            .sort_by(|left, right| left.0.cmp(&right.0).then_with(|| left.1.cmp(&right.1)));

        let mut planned: Vec<SessionGitStatusRefreshTarget> = git_stale
            .into_iter()
            .take(MAX_GIT_PROBES_PER_PASS)
            .map(
                |(_, cwd, tier, stamp_changed, pre_stamp)| SessionGitStatusRefreshTarget {
                    previous: self.entries.get(&cwd).cloned(),
                    cwd,
                    tier,
                    git_due: true,
                    stamp_changed,
                    pre_stamp,
                },
            )
            .collect();

        planned.extend(
            pr_only_stale
                .into_iter()
                .take(MAX_PULL_REQUEST_PROBES_PER_PASS)
                .map(|(_, cwd, tier, pre_stamp)| SessionGitStatusRefreshTarget {
                    previous: self.entries.get(&cwd).cloned(),
                    cwd,
                    tier,
                    git_due: false,
                    stamp_changed: false,
                    pre_stamp,
                }),
        );

        planned
    }

    /*
    Phase three: fold the probe results back in and report which cwds MEANINGFULLY
    changed. `updatedAt` moves on every successful probe (it is the freshness
    stamp clients render), so it is deliberately excluded from the comparison —
    otherwise every pass would emit a presentation delta for every session.
    */
    pub(super) fn apply_refresh(
        &mut self,
        results: Vec<(String, SessionGitStatusEntry)>,
    ) -> Vec<String> {
        let mut changed = Vec::new();
        for (cwd, mut entry) in results {
            let previous = self
                .entries
                .get(&cwd)
                .and_then(|entry| entry.status.clone());
            if !git_status_is_meaningfully_equal(previous.as_ref(), entry.status.as_ref()) {
                entry.unchanged_streak = 0;
                changed.push(cwd.clone());
            }
            self.entries.insert(cwd, entry);
        }
        changed
    }
}

fn git_status_is_meaningfully_equal(
    left: Option<&SessionGitStatus>,
    right: Option<&SessionGitStatus>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => {
            left.branch == right.branch
                && left.additions == right.additions
                && left.deletions == right.deletions
                && left.pull_request == right.pull_request
        }
        _ => false,
    }
}
