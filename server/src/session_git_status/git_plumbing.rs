use super::*;

// ---------------------------------------------------------------------------
// pure git plumbing
// ---------------------------------------------------------------------------

/// The repository's default branch and the ref to diff against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultBranch {
    pub name: String,
    pub git_ref: String,
}

/*
Default-branch resolution, most authoritative first:

1. `origin/HEAD` — what the remote itself says its default branch is.
2. `origin/main` then `origin/master` — repositories cloned before git started
   writing `origin/HEAD`, which is most of them.
3. local `main` then `master` — repositories with no remote at all.

`None` means "this repository has no recognizable default branch" (a fresh repo
whose only branch is the feature branch, say), and the caller then reports the
working tree against HEAD instead of inventing a base.
*/
pub fn resolve_default_branch(run: &dyn Fn(&[&str]) -> Option<String>) -> Option<DefaultBranch> {
    if let Some(value) = run(&[
        "symbolic-ref",
        "--quiet",
        "--short",
        "refs/remotes/origin/HEAD",
    ]) {
        if let Some(name) = value
            .trim()
            .strip_prefix("origin/")
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            return Some(DefaultBranch {
                name: name.to_string(),
                git_ref: format!("refs/remotes/origin/{name}"),
            });
        }
    }
    for name in ["main", "master"] {
        let git_ref = format!("refs/remotes/origin/{name}");
        if git_ref_exists(run, &git_ref) {
            return Some(DefaultBranch {
                name: name.to_string(),
                git_ref,
            });
        }
    }
    for name in ["main", "master"] {
        let git_ref = format!("refs/heads/{name}");
        if git_ref_exists(run, &git_ref) {
            return Some(DefaultBranch {
                name: name.to_string(),
                git_ref,
            });
        }
    }
    None
}

fn git_ref_exists(run: &dyn Fn(&[&str]) -> Option<String>, git_ref: &str) -> bool {
    run(&["rev-parse", "--verify", "--quiet", git_ref])
        .map(|value| !value.trim().is_empty())
        .unwrap_or(false)
}

/*
The whole per-cwd git answer, expressed over a command runner so the plumbing is
testable against fakes as well as real repositories.

Diff base:
- On a feature branch, the base is `merge-base(default, HEAD)`, so the counts are
  "everything this branch did": commits on the branch PLUS staged PLUS unstaged.
  `git diff <base>` compares a commit against the WORKING TREE, so one command
  covers all three.
- On the default branch itself (or with no default branch, or with unrelated
  histories) the base is HEAD, so the counts are the uncommitted work.

Untracked files are deliberately not counted: they are not part of any diff and
counting them would need a per-file `--no-index` pass whose cost scales with
whatever build output happens to be lying around.
*/
pub fn probe_git_status_with(run: &dyn Fn(&[&str]) -> Option<String>) -> Option<SessionGitProbe> {
    let is_inside_work_tree = run(&["rev-parse", "--is-inside-work-tree"])
        .map(|value| value.trim() == "true")
        .unwrap_or(false);
    if !is_inside_work_tree {
        return None;
    }
    let branch = run(&["symbolic-ref", "--quiet", "--short", "HEAD"])
        .map(|value| value.trim().to_string())
        .filter(|branch| !branch.is_empty());
    let default_branch = resolve_default_branch(run);
    let base = match &default_branch {
        Some(default_branch) if branch.as_deref() != Some(default_branch.name.as_str()) => {
            run(&["merge-base", default_branch.git_ref.as_str(), "HEAD"])
                .map(|value| value.trim().to_string())
                .filter(|base| !base.is_empty())
        }
        _ => None,
    };
    let base = base.unwrap_or_else(|| "HEAD".to_string());
    // A submodule with only uncommitted work inside it adds `0 0 <path>`, never a line, but git
    // checks every submodule's work tree to find that out: about three times the CPU of the diff
    // itself in a repository with nine submodules (measured 2026-11-04, issues-1027/macos-perf).
    // A submodule moved to another commit still counts.
    let numstat = run(&[
        "diff",
        "--numstat",
        "--ignore-submodules=dirty",
        base.as_str(),
        "--",
    ])
    .unwrap_or_default();
    let (additions, deletions) = parse_git_numstat(&numstat);
    Some(SessionGitProbe {
        branch,
        additions,
        deletions,
    })
}

/// `git diff --numstat` is machine output ("adds<TAB>dels<TAB>path"), unlike
/// `--shortstat`, so it survives locales and rename lines. Binary files report
/// `-` and contribute nothing.
pub fn parse_git_numstat(output: &str) -> (i64, i64) {
    let mut additions = 0_i64;
    let mut deletions = 0_i64;
    for line in output.lines() {
        let mut columns = line.split('\t');
        let Some(added) = columns.next() else {
            continue;
        };
        let Some(removed) = columns.next() else {
            continue;
        };
        additions += added.trim().parse::<i64>().unwrap_or(0);
        deletions += removed.trim().parse::<i64>().unwrap_or(0);
    }
    (additions, deletions)
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ParsedNumstat {
    pub(crate) additions: i64,
    pub(crate) deletions: i64,
    pub(crate) file_count: i64,
    pub(crate) paths: Vec<String>,
    /// `true` only when every path in the diff was preserved verbatim (no truncation at
    /// `MAX_TRACKED_DIRTY_PATHS`, no lossy UTF-8 replacement characters).
    pub(crate) paths_complete: bool,
}

/// Parses `git diff --numstat -z` output, preserving exact filenames (including leading/trailing
/// spaces, UTF-8, and rename pairs) without Git C-quoting.
pub(crate) fn parse_git_numstat_z(output: &str) -> ParsedNumstat {
    let mut additions = 0_i64;
    let mut deletions = 0_i64;
    let mut file_count = 0_i64;
    let mut paths = Vec::new();
    let mut paths_complete = true;
    let mut parts = output.split('\0');
    while let Some(record) = parts.next() {
        if record.is_empty() {
            continue;
        }
        let mut columns = record.splitn(3, '\t');
        let Some(added) = columns.next() else {
            continue;
        };
        let Some(removed) = columns.next() else {
            continue;
        };
        let Some(path_col) = columns.next() else {
            continue;
        };
        additions += added.trim().parse::<i64>().unwrap_or(0);
        deletions += removed.trim().parse::<i64>().unwrap_or(0);
        file_count += 1;

        let mut push_path = |raw: &str| {
            if raw.is_empty() || raw.contains('\u{FFFD}') {
                paths_complete = false;
                return;
            }
            if paths.len() < git_stamp::MAX_TRACKED_DIRTY_PATHS {
                paths.push(raw.to_string());
            } else {
                paths_complete = false;
            }
        };

        if path_col.is_empty() {
            // Rename/copy under `-z`: `<add>\t<del>\t\0<old_path>\0<new_path>\0`.
            let old_path = parts.next().unwrap_or("");
            let new_path = parts.next().unwrap_or("");
            push_path(old_path);
            push_path(new_path);
        } else {
            push_path(path_col);
        }
    }
    ParsedNumstat {
        additions,
        deletions,
        file_count,
        paths,
        paths_complete,
    }
}

pub(crate) struct FastGitProbeOutcome {
    pub(crate) probe: SessionGitProbe,
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    pub(crate) dirty_paths: Vec<String>,
    /// Original observation time when this answer came from reusing a partial-walk (`!walked_all`)
    /// shared worktree fact, so outer caches preserve its 10s expiry instead of re-stamping now.
    #[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
    pub(crate) reused_partial_observed_at: Option<Instant>,
}

/// Fast path for `probe_git_status_with`: reads `HEAD` and the default branch directly from
/// `.git` (loose refs + `packed-refs`, 0 subprocesses), memoizes immutable commit-pair queries
/// (`merge-base(default_oid, head_oid)` and commit-to-commit `diff base_oid head_oid`), and
/// reuses complete-coverage `WorktreeTrackedFact` entries when running at the worktree root.
/// Falls back to `probe_git_status_with` on reftable repos or unreadable `HEAD`, and preserves
/// Git admission (`safe.directory`) and command failures without fabricating clean counts.
pub(crate) fn probe_git_status_fast_with(
    layout: &git_stamp::RepoLayout,
    invalidation_gen: u64,
    fact_max_age: Duration,
    is_worktree_root: bool,
    run: &dyn Fn(&[&str]) -> Option<String>,
) -> Option<FastGitProbeOutcome> {
    let Some(head) = git_stamp::read_head_info(layout) else {
        return probe_git_status_with(run).map(|probe| FastGitProbeOutcome {
            probe,
            dirty_paths: Vec::new(),
            reused_partial_observed_at: None,
        });
    };
    let default_branch = match git_stamp::read_default_branch_fast(layout) {
        git_stamp::FastDefaultBranch::Resolved(resolved) => resolved,
        git_stamp::FastDefaultBranch::FallbackToGit => {
            return probe_git_status_with(run).map(|probe| FastGitProbeOutcome {
                probe,
                dirty_paths: Vec::new(),
                reused_partial_observed_at: None,
            });
        }
    };
    let Some(head_oid) = head.oid.as_deref() else {
        // Unborn branch: still verify Git admits this worktree (e.g. `safe.directory`).
        let admitted = run(&["rev-parse", "--is-inside-work-tree"])
            .is_some_and(|value| value.trim() == "true");
        if !admitted {
            return None;
        }
        return Some(FastGitProbeOutcome {
            probe: SessionGitProbe {
                branch: head.branch,
                additions: 0,
                deletions: 0,
            },
            dirty_paths: Vec::new(),
            reused_partial_observed_at: None,
        });
    };

    let mut merge_base_unavailable = false;
    let (base_arg, base_oid_opt) = match &default_branch {
        Some((default, default_oid)) if head.branch.as_deref() != Some(default.name.as_str()) => {
            if default_oid.as_deref() == Some(head_oid) {
                ("HEAD".to_string(), Some(head_oid.to_string()))
            } else if let Some(def_oid) = default_oid.as_deref() {
                let merge_base =
                    match git_stamp::cached_merge_base(&layout.common_dir, def_oid, head_oid) {
                        Some(cached) => Some(cached),
                        None => {
                            // Query Git with the exact immutable OIDs used as cache keys so a
                            // concurrent ref move cannot bind a result to a different pair, and
                            // never memoize failed queries.
                            let computed = run(&["merge-base", def_oid, head_oid])
                                .map(|value| value.trim().to_string())
                                .filter(|base| !base.is_empty());
                            if let Some(mb) = &computed {
                                git_stamp::remember_merge_base(
                                    &layout.common_dir,
                                    def_oid,
                                    head_oid,
                                    mb.clone(),
                                );
                            }
                            computed
                        }
                    };
                match merge_base {
                    Some(mb) => (mb.clone(), Some(mb)),
                    None => {
                        merge_base_unavailable = true;
                        ("HEAD".to_string(), Some(head_oid.to_string()))
                    }
                }
            } else {
                match run(&["merge-base", default.git_ref.as_str(), head_oid])
                    .map(|value| value.trim().to_string())
                    .filter(|base| !base.is_empty())
                {
                    Some(mb) => (mb.clone(), Some(mb)),
                    None => {
                        merge_base_unavailable = true;
                        ("HEAD".to_string(), Some(head_oid.to_string()))
                    }
                }
            }
        }
        _ => ("HEAD".to_string(), Some(head_oid.to_string())),
    };

    let diff_against_head = base_arg == "HEAD" || base_oid_opt.as_deref() == Some(head_oid);
    let known_fact = (is_worktree_root && !merge_base_unavailable)
        .then(|| git_stamp::lookup_worktree_tracked_fact(layout, invalidation_gen, fact_max_age))
        .flatten();
    if let Some(fact) = &known_fact {
        if fact.head_oid.as_deref() == Some(head_oid) {
            if diff_against_head {
                if let Some((additions, deletions, _)) = fact.head_diff_numstat {
                    return Some(FastGitProbeOutcome {
                        probe: SessionGitProbe {
                            branch: head.branch,
                            additions,
                            deletions,
                        },
                        dirty_paths: fact.dirty_paths.clone(),
                        reused_partial_observed_at: (!fact.walked_all).then_some(fact.observed_at),
                    });
                }
            } else if fact.tracked_clean && fact.walked_all {
                if let Some(base_oid) = base_oid_opt.as_deref() {
                    if let Some((additions, deletions)) =
                        git_stamp::cached_committed_diff(&layout.common_dir, base_oid, head_oid)
                    {
                        return Some(FastGitProbeOutcome {
                            probe: SessionGitProbe {
                                branch: head.branch,
                                additions,
                                deletions,
                            },
                            dirty_paths: fact.dirty_paths.clone(),
                            reused_partial_observed_at: None,
                        });
                    }
                    // Populate the commit-pair cache strictly from a commit-to-commit diff
                    // between `base_oid` and `head_oid`, never from a live worktree diff.
                    let numstat = run(&[
                        "diff",
                        "--numstat",
                        "-z",
                        "--ignore-submodules=dirty",
                        base_oid,
                        head_oid,
                        "--",
                    ])?;
                    let parsed = parse_git_numstat_z(&numstat);
                    git_stamp::remember_committed_diff(
                        &layout.common_dir,
                        base_oid,
                        head_oid,
                        (parsed.additions, parsed.deletions),
                    );
                    return Some(FastGitProbeOutcome {
                        probe: SessionGitProbe {
                            branch: head.branch,
                            additions: parsed.additions,
                            deletions: parsed.deletions,
                        },
                        dirty_paths: fact.dirty_paths.clone(),
                        reused_partial_observed_at: None,
                    });
                }
            }
        }
    }

    let pre = is_worktree_root.then(|| git_stamp::capture_pre_read_stamp(layout));
    let numstat = run(&[
        "diff",
        "--numstat",
        "-z",
        "--ignore-submodules=dirty",
        base_arg.as_str(),
        "--",
    ])?;
    let parsed = parse_git_numstat_z(&numstat);

    if diff_against_head && is_worktree_root {
        if let Some(pre) = &pre {
            git_stamp::record_worktree_tracked_fact(
                layout,
                pre,
                Some(head_oid.to_string()),
                parsed.file_count == 0,
                parsed.paths_complete,
                Some((parsed.additions, parsed.deletions, parsed.file_count)),
                parsed.paths.clone(),
            );
        }
    }

    Some(FastGitProbeOutcome {
        probe: SessionGitProbe {
            branch: head.branch,
            additions: parsed.additions,
            deletions: parsed.deletions,
        },
        dirty_paths: parsed.paths,
        reused_partial_observed_at: None,
    })
}

/*
`gh pr view --json number,state,url,isDraft`. gh's `state` is OPEN/CLOSED/MERGED
and draft-ness is a separate flag, so a draft is an OPEN PR with `isDraft: true`
while a merged or closed PR keeps its terminal state even if it was a draft. A
PR with no usable number or an unrecognized state is dropped rather than guessed
at: no badge beats a wrong badge, and the auto-settle rule reads the same value.
*/
pub fn parse_gh_pull_request_json(output: &str) -> Option<SessionPullRequest> {
    let value: Value = serde_json::from_str(output.trim()).ok()?;
    let number = value
        .get("number")
        .and_then(Value::as_i64)
        .filter(|number| *number > 0)?;
    let raw_state = value.get("state").and_then(Value::as_str)?;
    let is_draft = value
        .get("isDraft")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let state = parse_gh_pull_request_state(raw_state, is_draft)?;
    let url = value
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|url| !url.is_empty())
        .map(str::to_string);
    Some(SessionPullRequest { number, state, url })
}

pub fn parse_gh_pull_request_state(raw_state: &str, is_draft: bool) -> Option<PullRequestState> {
    match raw_state.trim().to_ascii_uppercase().as_str() {
        "MERGED" => Some(PullRequestState::Merged),
        "CLOSED" => Some(PullRequestState::Closed),
        "OPEN" => Some(if is_draft {
            PullRequestState::Draft
        } else {
            PullRequestState::Open
        }),
        _ => None,
    }
}
