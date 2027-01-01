//! Whether a commit is published in a public GitHub repository, asked of GitHub without a sign-in.

use std::io::Read;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::store::Answer;

/// A commit proven public isn't asked about again for this long: GitHub answers 60 compares an hour.
const PROOF_LASTS: Duration = Duration::from_secs(60 * 60);
/// Far above the 250 KB of a repository with 3,000 branches and tags.
const LONGEST_ANSWER: u64 = 32 * 1024 * 1024;

pub(super) struct GitHub {
    pub(super) site: String,
    pub(super) api: String,
}

impl Default for GitHub {
    fn default() -> Self {
        Self {
            site: "https://github.com".to_string(),
            api: "https://api.github.com".to_string(),
        }
    }
}

/// What a repository's branches and tags point to.
#[derive(Default)]
struct Tips {
    all: Vec<String>,
    main: Option<String>,
    named: Option<String>,
}

impl GitHub {
    /// CDXC:CloudBoxes 2026-12-31 WHY:
    /// A new worktree fetches its submodules without GitHub's branches, so git there can't tell a public file from a new one, and a sample key in Zed stopped every run. GitHub is asked instead, and the proof is that the commit is the tip of a branch or tag of the repository, or an ancestor of its main branch or of the branch `.gitmodules` names.
    /// That GitHub serves a commit by its number proves nothing: forks share one store, so a parent repository also serves commits that exist only in a fork or a pull request. Only people who may write to a repository move its branches and tags. `refs/pull/…` is left out for the same reason.
    /// The questions carry no sign-in, because a private repository would answer one. They go through `http_agent` and not git, which adds the user's credential helper, `.netrc` and headers by itself. They name the repository and commits, never a file. Every answer but a clear yes refuses the run.
    ///
    /// `address` is what `.gitmodules` says. The error says why there is no proof and what to do.
    pub(super) fn published(
        &self,
        address: &str,
        branch: Option<&str>,
        commit: &str,
    ) -> Answer<()> {
        static PROVEN: Mutex<Vec<(String, Instant)>> = Mutex::new(Vec::new());
        let name = repository(address).ok_or(
            "Ghostex can ask only about a full github.com address, and couldn't read the one in .gitmodules as that. Run `git fetch origin` in the submodule, then run this again.",
        )?;
        let question = format!("{} {name} {commit}", self.site);
        {
            let mut proven = PROVEN.lock().unwrap_or_else(|error| error.into_inner());
            proven.retain(|(_, at)| at.elapsed() < PROOF_LASTS);
            if proven.iter().any(|(known, _)| *known == question) {
                return Ok(());
            }
        }
        let tips = self.tips(&name, branch)?;
        let mut found = tips.all.iter().any(|tip| tip == commit);
        let mut asked: Option<&String> = None;
        for tip in [&tips.named, &tips.main].into_iter().flatten() {
            if found {
                break;
            }
            if asked != Some(tip) {
                found = self.contains(&name, tip, commit)?;
                asked = Some(tip);
            }
        }
        if !found {
            return Err(format!(
                "nothing shows that its commit {} is published in github.com/{name}: no branch or tag there points to it, and it isn't part of the main branch or the one .gitmodules names. If the key is made up and the commit is only on this computer, push it there. If it is in another branch there, run `git fetch origin` in the submodule. Then run this again.",
                short(commit)
            ));
        }
        PROVEN
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push((question, Instant::now()));
        Ok(())
    }

    /// Git's own question for branches and tags (protocol version 2, `ls-refs`).
    fn tips(&self, name: &str, branch: Option<&str>) -> Answer<Tips> {
        let mut question = packet("command=ls-refs\n");
        question.push_str("0001");
        for line in [
            "peel\n",
            "ref-prefix HEAD\n",
            "ref-prefix refs/heads/\n",
            "ref-prefix refs/tags/\n",
        ] {
            question.push_str(&packet(line));
        }
        question.push_str("0000");
        let answer = agent()
            .post(format!("{}/{name}.git/git-upload-pack", self.site))
            .header("Git-Protocol", "version=2")
            .header("Content-Type", "application/x-git-upload-pack-request")
            .send(question.as_bytes());
        let body = read(answer, name)?.ok_or_else(|| {
            format!("github.com/{name} isn't a public repository, or it moved. If it moved, put its new address in .gitmodules. If it is private and the commit is already pushed there, run `git fetch origin` in the submodule. Then run it again.")
        })?;
        let named = branch.map(|branch| format!("refs/heads/{branch}"));
        read_tips(&body, named.as_deref()).ok_or_else(|| unclear(name))
    }

    /// Whether `commit` is `tip` or one of the commits before it.
    fn contains(&self, name: &str, tip: &str, commit: &str) -> Answer<bool> {
        // The first page would bring the changed files.
        let answer = agent()
            .get(format!(
                "{}/repos/{name}/compare/{tip}...{commit}?per_page=1&page=2",
                self.api
            ))
            .header("Accept", "application/vnd.github+json")
            .call();
        // It answers "not found" for a commit it doesn't have, or one with no history in common.
        let Some(body) = read(answer, name)? else {
            return Ok(false);
        };
        let body: Value = serde_json::from_slice(&body).map_err(|_| unclear(name))?;
        match body["status"].as_str() {
            Some("identical" | "behind") => {
                Ok(body["merge_base_commit"]["sha"].as_str() == Some(commit))
            }
            Some("ahead" | "diverged") => Ok(false),
            _ => Err(unclear(name)),
        }
    }
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| {
        crate::http_agent::build_agent(
            crate::http_agent::config()
                .timeout_connect(Some(Duration::from_secs(5)))
                .timeout_global(Some(Duration::from_secs(10)))
                .max_redirects(0)
                .user_agent("Ghostex")
                .http_status_as_error(false)
                .build(),
        )
    })
}

/// The body of a good answer, or none when GitHub shows nothing there to someone without a sign-in.
fn read(
    answer: Result<ureq::http::Response<ureq::Body>, ureq::Error>,
    name: &str,
) -> Answer<Option<Vec<u8>>> {
    let unreachable = || {
        format!("GitHub couldn't be reached or didn't answer in time when asked whether github.com/{name} has published it. Check the internet connection, then run it again.")
    };
    let answer = answer.map_err(|_| unreachable())?;
    let limit_used_up = crate::http_agent::header(&answer, "x-ratelimit-remaining") == Some("0")
        || crate::http_agent::header(&answer, "retry-after").is_some();
    match answer.status().as_u16() {
        200 => {
            let mut body = Vec::new();
            answer
                .into_body()
                .into_reader()
                .take(LONGEST_ANSWER)
                .read_to_end(&mut body)
                .map_err(|_| unreachable())?;
            Ok(Some(body))
        }
        429 => Err(limit(name)),
        403 if limit_used_up => Err(limit(name)),
        300..=399 | 401 | 404 => Ok(None),
        _ => Err(unclear(name)),
    }
}

fn limit(name: &str) -> String {
    format!("GitHub takes no more questions from this computer for now, so it couldn't say whether github.com/{name} has published it. Wait up to an hour, then run it again.")
}

fn unclear(name: &str) -> String {
    format!("GitHub gave no clear answer about whether github.com/{name} has published it. Run it again in a few minutes.")
}

fn short(commit: &str) -> &str {
    commit.get(..10).unwrap_or(commit)
}

/// One line as git sends it: its length in four hex digits, then the line.
fn packet(line: &str) -> String {
    format!("{:04x}{line}", line.len() + 4)
}

/// `<commit> <name>[ peeled:<commit>]` packets up to the empty one that ends the list. `None` when the
/// answer is anything else or stops early.
fn read_tips(mut body: &[u8], named: Option<&str>) -> Option<Tips> {
    let mut tips = Tips::default();
    loop {
        let length = std::str::from_utf8(body.get(..4)?).ok()?;
        let length = usize::from_str_radix(length, 16).ok()?;
        if length == 0 {
            return Some(tips);
        }
        let line = String::from_utf8_lossy(body.get(4..length)?).into_owned();
        body = &body[length..];
        let mut words = line.trim_end().split(' ');
        let (id, name) = (words.next()?, words.next()?);
        if id.len() != 40 || !id.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        if name == "HEAD" {
            tips.main = Some(id.to_string());
        } else if name.starts_with("refs/heads/") || name.starts_with("refs/tags/") {
            if Some(name) == named {
                tips.named = Some(id.to_string());
            }
            tips.all.push(id.to_string());
            // A tag with a message is an object of its own that points to the commit.
            tips.all.extend(
                words
                    .filter_map(|word| word.strip_prefix("peeled:"))
                    .map(str::to_string),
            );
        }
    }
}

/// `owner/name` of a repository on github.com.
fn repository(address: &str) -> Option<String> {
    let address = super::source::public_address(address)?;
    let path = address.strip_prefix("https://github.com/")?;
    let path = path.trim_end_matches('/');
    let (owner, name) = path.strip_suffix(".git").unwrap_or(path).split_once('/')?;
    let plain = |part: &str| {
        !part.is_empty()
            && !part.starts_with('.')
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
    };
    (plain(owner) && plain(name)).then(|| format!("{owner}/{name}"))
}
