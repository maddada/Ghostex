//! What a session link points at: a GitHub PR, a GitHub issue, a Linear issue or a Jira issue,
//! named by a key that stays the same whichever way the link was written (`#318` from the
//! session's repo, a full URL, `ghx-142`).

/// The kinds a session can be linked to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum SessionLinkKind {
    PullRequest,
    Issue,
    Linear,
    /// A Jira issue. Clients that know only the first three draw it as a plain ticket.
    Jira,
}

impl SessionLinkKind {
    pub(crate) fn as_wire(self) -> &'static str {
        match self {
            Self::PullRequest => "pullRequest",
            Self::Issue => "issue",
            Self::Linear => "linear",
            Self::Jira => "jira",
        }
    }

    fn key_prefix(self) -> &'static str {
        match self {
            Self::PullRequest => "pr",
            Self::Issue => "issue",
            Self::Linear => "linear",
            Self::Jira => "jira",
        }
    }
}

/// One link target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SessionLinkRef {
    /// `owner/repo` is lowercase, so two spellings of one repo are one link.
    Github {
        kind: SessionLinkKind,
        repo: String,
        number: u64,
    },
    /// `GHX-142`, uppercase.
    Linear { identifier: String },
    /// `ACM-12`, uppercase. It joins a session's links through its branch or its hand-set
    /// `workLinks.jiraIssues`, like a Linear ticket.
    Jira { key: String },
    /// A GitLab merge request, on gitlab.com or a self-hosted GitLab: `host` (lowercase, with a
    /// port when it has one) and the project's `group[/subgroup]/project` path (lowercase). Clients
    /// see it as a pull request (`kind: "pullRequest"`), so the MR chip, Watch, Merge, Ready, Close
    /// and Fix work as they do for a GitHub PR.
    ///
    /// CDXC:SessionLinks 2026-12-10 WHY:
    /// Issue #1552: a session on a self-hosted GitLab could not be linked to its merge request ("is not a GitHub PR or issue"), so none of the PR link features worked there. MRs are read and acted on through `glab` (session_links/gitlab_merge_requests.rs); the key's own `mr:` prefix keeps them apart from GitHub PRs, and clients treat keys as opaque.
    Gitlab {
        host: String,
        project: String,
        number: u64,
    },
}

impl SessionLinkRef {
    /// Whether the link may join a session, or be suggested for it, without a person adding it:
    /// a GitHub PR or issue only when it is in one of the session's own repos (`repos`, its
    /// checkout's `origin` and `upstream`, lowercase); a Linear ticket always, as before (the pass
    /// keeps only IDs of the Linear teams the project's key sees).
    ///
    /// CDXC:SessionLinks 2026-10-24 DECISION:
    /// User: "completely unrelated pr from different repo being suggested to be linked to session in my own repo... doesn't make any sense pls fix" (a merged PR of joeblau/voice suggested for a Ghostex session whose chat had read it). Suggestions, PRs and issues the agent opened, and issues a linked PR closes come only from the project's own repos; a link to any repo can still be added by hand, and links a person added or pinned are never dropped.
    pub(crate) fn in_repos(&self, repos: &[String]) -> bool {
        match self {
            Self::Github { repo, .. } => repos.iter().any(|own| own == repo),
            Self::Gitlab { host, project, .. } => {
                let own_project = format!("{host}/{project}");
                repos.iter().any(|own| *own == own_project)
            }
            Self::Linear { .. } | Self::Jira { .. } => true,
        }
    }

    pub(crate) fn kind(&self) -> SessionLinkKind {
        match self {
            Self::Github { kind, .. } => *kind,
            Self::Gitlab { .. } => SessionLinkKind::PullRequest,
            Self::Linear { .. } => SessionLinkKind::Linear,
            Self::Jira { .. } => SessionLinkKind::Jira,
        }
    }

    /// `pr:owner/repo#318`, `issue:owner/repo#305`, `linear:GHX-142` or `jira:ACM-12`: what
    /// storage, the removed list and clients name a link by.
    pub(crate) fn key(&self) -> String {
        match self {
            Self::Github { kind, repo, number } => {
                format!("{}:{repo}#{number}", kind.key_prefix())
            }
            Self::Gitlab {
                host,
                project,
                number,
            } => format!("mr:{host}/{project}!{number}"),
            Self::Linear { identifier } => format!("linear:{identifier}"),
            Self::Jira { key } => format!("jira:{key}"),
        }
    }

    pub(crate) fn from_key(key: &str) -> Option<Self> {
        let (prefix, rest) = key.trim().split_once(':')?;
        match prefix {
            // `mr:git.example.com/group/project!194`; a host with a port keeps its `:`.
            "mr" => {
                let (path, number) = rest.rsplit_once('!')?;
                let (host, project) = path.split_once('/')?;
                Some(Self::Gitlab {
                    host: normalize_gitlab_host(host)?,
                    project: normalize_gitlab_project(project)?,
                    number: number.parse().ok().filter(|number: &u64| *number > 0)?,
                })
            }
            "linear" => crate::work_mode::normalize_linear_identifier(rest)
                .map(|identifier| Self::Linear { identifier }),
            "jira" => crate::work_mode::normalize_jira_key(rest).map(|key| Self::Jira { key }),
            "pr" | "issue" => {
                let (repo, number) = rest.rsplit_once('#')?;
                let repo = normalize_repo(repo)?;
                let number = number.parse().ok().filter(|number: &u64| *number > 0)?;
                Some(Self::Github {
                    kind: if prefix == "pr" {
                        SessionLinkKind::PullRequest
                    } else {
                        SessionLinkKind::Issue
                    },
                    repo,
                    number,
                })
            }
            // Anything else (a retired ticket command's `fixture:ACM-12`, say) is no link.
            _ => None,
        }
    }

    /// The GitHub page of a PR or issue. A Linear issue's URL comes from Linear itself.
    pub(crate) fn github_url(&self) -> Option<String> {
        match self {
            Self::Github { kind, repo, number } => Some(format!(
                "https://github.com/{repo}/{}/{number}",
                if *kind == SessionLinkKind::PullRequest {
                    "pull"
                } else {
                    "issues"
                }
            )),
            Self::Gitlab { .. } | Self::Linear { .. } | Self::Jira { .. } => None,
        }
    }

    /// The page of a GitHub PR or issue, or of a GitLab merge request. A Linear issue's URL comes
    /// from Linear itself.
    pub(crate) fn web_url(&self) -> Option<String> {
        match self {
            Self::Gitlab {
                host,
                project,
                number,
            } => Some(format!(
                "https://{host}/{project}/-/merge_requests/{number}"
            )),
            _ => self.github_url(),
        }
    }

    /// `#318` in the session's own repo, `repo#318` in another one, `GHX-142` for Linear; a GitLab
    /// merge request is `!194` in its own project (GitLab's own way of naming one), `project!194`
    /// in another.
    pub(crate) fn label(&self, session_repo: Option<&str>) -> String {
        match self {
            Self::Github { repo, number, .. } => {
                if session_repo.is_some_and(|own| own.eq_ignore_ascii_case(repo)) {
                    format!("#{number}")
                } else {
                    let name = repo.rsplit('/').next().unwrap_or(repo);
                    format!("{name}#{number}")
                }
            }
            Self::Gitlab {
                host,
                project,
                number,
            } => {
                let own = format!("{host}/{project}");
                if session_repo.is_some_and(|repo| repo.eq_ignore_ascii_case(&own)) {
                    format!("!{number}")
                } else {
                    let name = project.rsplit('/').next().unwrap_or(project);
                    format!("{name}!{number}")
                }
            }
            Self::Linear { identifier } => identifier.clone(),
            Self::Jira { key } => key.clone(),
        }
    }
}

/// `Owner/Repo` → `owner/repo`; anything that is not two path segments → `None`.
pub(crate) fn normalize_repo(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches(".git");
    let (owner, name) = text.split_once('/')?;
    let valid = |part: &str| {
        !part.is_empty()
            && part
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}").to_ascii_lowercase())
}

/// A GitHub PR or issue URL (`https://github.com/o/r/pull/12`, `…/issues/5`, with or without
/// a trailing `/files`, `#issuecomment-…` or query).
pub(crate) fn parse_github_url(text: &str) -> Option<SessionLinkRef> {
    let rest = text
        .trim()
        .strip_prefix("https://")
        .or_else(|| text.trim().strip_prefix("http://"))?;
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let rest = rest.strip_prefix("github.com/")?;
    let mut parts = rest.split(['/', '#', '?']);
    let owner = parts.next()?;
    let name = parts.next()?;
    let kind = match parts.next()? {
        "pull" => SessionLinkKind::PullRequest,
        "issues" => SessionLinkKind::Issue,
        _ => return None,
    };
    let number = parts
        .next()?
        .parse()
        .ok()
        .filter(|number: &u64| *number > 0)?;
    Some(SessionLinkRef::Github {
        kind,
        repo: normalize_repo(&format!("{owner}/{name}"))?,
        number,
    })
}

/// A Linear issue URL (`https://linear.app/<workspace>/issue/GHX-142/some-title`).
pub(crate) fn parse_linear_url(text: &str) -> Option<SessionLinkRef> {
    let (_, identifier) = super::linear_url_parts(text)?;
    Some(SessionLinkRef::Linear { identifier })
}

/// A host as a link key keeps it: lowercase, with its port when it has one.
fn normalize_gitlab_host(text: &str) -> Option<String> {
    let host = text.trim().to_ascii_lowercase();
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, Some(port)),
        None => (host.as_str(), None),
    };
    let valid_name = !name.is_empty()
        && name.contains('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.'));
    let valid_port = port.is_none_or(|port| {
        !port.is_empty() && port.len() <= 5 && port.chars().all(|c| c.is_ascii_digit())
    });
    (valid_name && valid_port).then_some(host)
}

/// `Group/Sub/Project.git` → `group/sub/project`: at least two path segments of GitLab's
/// characters, none of them `-` (the separator before `merge_requests`), `.` or `..`.
fn normalize_gitlab_project(text: &str) -> Option<String> {
    let text = text.trim().trim_matches('/').trim_end_matches(".git");
    let segments: Vec<&str> = text.split('/').collect();
    let valid = segments.len() >= 2
        && segments.iter().all(|segment| {
            !segment.is_empty()
                && !matches!(*segment, "-" | "." | "..")
                && segment
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        });
    valid.then(|| text.to_ascii_lowercase())
}

/// A GitLab merge request URL on any host (`https://git.example.com/group/project/-/merge_requests/194`,
/// with or without a trailing `/diffs`, `#note_…` or query). The `/-/merge_requests/` path is
/// GitLab's own, so a self-hosted GitLab whose name says nothing of GitLab is recognized too
/// (CDXC:Git 2026-12-10 in packages/gx-protocol/src/git_provider.rs).
pub(crate) fn parse_gitlab_merge_request_url(text: &str) -> Option<SessionLinkRef> {
    let text = text.trim();
    let rest = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))?;
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/')?;
    let (project, after) = path.split_once("/-/merge_requests/")?;
    let number = after
        .split('/')
        .next()?
        .parse()
        .ok()
        .filter(|n: &u64| *n > 0)?;
    Some(SessionLinkRef::Gitlab {
        host: normalize_gitlab_host(host)?,
        project: normalize_gitlab_project(project)?,
        number,
    })
}

/// A GitHub PR or issue URL, or a GitLab merge request URL.
pub(crate) fn parse_pull_request_or_issue_url(text: &str) -> Option<SessionLinkRef> {
    parse_github_url(text).or_else(|| parse_gitlab_merge_request_url(text))
}

/// `host/group/project` (lowercase) of a GitLab remote URL (HTTPS, SSH or `git@host:path`), for
/// the session repo of a checkout whose `origin` is on GitLab. A GitHub repo is `owner/repo`, so a
/// session repo with two or more `/` is a GitLab project (`gitlab_session_project`).
pub(crate) fn gitlab_project_of_remote_url(remote_url: &str) -> Option<String> {
    let url = remote_url.trim();
    let host = ghostex_gx_protocol::git_provider::extract_remote_host(url)?;
    let path = if let Some((_, rest)) = url.split_once("://") {
        rest.split_once('/')?.1
    } else {
        url.split_once(':')?.1
    };
    let project = normalize_gitlab_project(path)?;
    Some(format!("{host}/{project}"))
}

/// The GitLab `(host, project)` a session repo names, when it is one (`host/group/project`).
pub(crate) fn gitlab_session_project(session_repo: &str) -> Option<(String, String)> {
    let (host, project) = session_repo.split_once('/')?;
    project.contains('/').then(|| {
        (
            host.to_ascii_lowercase(),
            project.trim_matches('/').to_ascii_lowercase(),
        )
    })
}

/// A merge request typed as `!194` (the session's own GitLab project) or `group/project!194`.
fn parse_gitlab_reference(text: &str, session_repo: Option<&str>) -> Option<SessionLinkRef> {
    let (before, number) = text.rsplit_once('!')?;
    let number = number.trim().parse().ok().filter(|n: &u64| *n > 0)?;
    let own = session_repo.and_then(gitlab_session_project);
    let (host, project) = if before.trim().is_empty() {
        own?
    } else {
        // `group/project!194` is of the session's GitLab host.
        (own?.0, normalize_gitlab_project(before)?)
    };
    Some(SessionLinkRef::Gitlab {
        host,
        project,
        number,
    })
}

/// What a person or an agent typed to add a link: a GitHub, GitLab merge request or Linear URL,
/// `#318` or `318` (a PR or issue of the session's repo; `kind_hint` says which, a PR when
/// absent), `owner/repo#318`, `!194` or `group/project!194` (a merge request of the session's
/// GitLab), or a Linear ID. In a GitLab project a bare number is a merge request.
pub(crate) fn parse_link_input(
    text: &str,
    session_repo: Option<&str>,
    kind_hint: Option<SessionLinkKind>,
) -> Option<SessionLinkRef> {
    let text = text.trim();
    if let Some(link) = parse_pull_request_or_issue_url(text).or_else(|| parse_linear_url(text)) {
        return Some(link);
    }
    if text.contains('!') {
        return parse_gitlab_reference(text, session_repo);
    }
    let gitlab = session_repo.and_then(gitlab_session_project);
    if let Some((host, project)) = &gitlab {
        // A number in a GitLab project is a merge request; its issues are not read, so `#5` as
        // an issue names nothing.
        if let Ok(number) = text.trim_start_matches('#').parse::<u64>() {
            let merge_request = matches!(kind_hint, None | Some(SessionLinkKind::PullRequest));
            return (merge_request && number > 0).then(|| SessionLinkRef::Gitlab {
                host: host.clone(),
                project: project.clone(),
                number,
            });
        }
    }
    // A GitHub number is of the session's GitHub repo only.
    let session_repo = session_repo.filter(|_| gitlab.is_none());
    let github_kind = match kind_hint {
        Some(SessionLinkKind::Issue) => SessionLinkKind::Issue,
        _ => SessionLinkKind::PullRequest,
    };
    if let Some((repo, number)) = text.split_once('#') {
        if !repo.is_empty() {
            let number = number
                .trim()
                .parse()
                .ok()
                .filter(|number: &u64| *number > 0)?;
            return Some(SessionLinkRef::Github {
                kind: github_kind,
                repo: normalize_repo(repo)?,
                number,
            });
        }
    }
    if let Ok(number) = text.trim_start_matches('#').parse::<u64>() {
        if number == 0 || kind_hint == Some(SessionLinkKind::Linear) {
            return None;
        }
        return Some(SessionLinkRef::Github {
            kind: github_kind,
            repo: session_repo?.to_ascii_lowercase(),
            number,
        });
    }
    crate::work_mode::normalize_linear_identifier(text)
        .map(|identifier| SessionLinkRef::Linear { identifier })
}
