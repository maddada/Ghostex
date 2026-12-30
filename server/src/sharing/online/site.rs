//! The user's own repository on GitHub that holds their locked pages, and GitHub Pages on it. All
//! through the user's `gh` sign-in: Ghostex never sees or keeps a token.
//!
//! CDXC:Sharing 2026-12-28 WHY:
//! The repository's branch is always exactly one commit without a parent, put in place of the last one. With a normal history every page ever shared would stay in it for anyone to download. GitHub still gives out an old commit by its number for as long as it likes, and lists the numbers in the account's public events for 30 days. So someone who had the link can go on opening an ended page; without the link its file is only noise. Only deleting the repository on GitHub removes it for certain.
//! Replacing a branch would destroy a repository the user made for something else, so one without [`MARKER`] in it is never touched. The push names the commit it replaces (`--force-with-lease`), so two computers that share at the same moment can't drop each other's pages.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    platform::{
        git_program::git_command,
        process::{run_bounded, Keep, RunLimits, Unfinished},
    },
    work_mode::github_projects::run_gh_full,
};

pub(super) const REPOSITORY: &str = "ghostex-pages";
const MARKER: &str = ".ghostex-pages";
const ABOUT: &str = "Locked pages shared from Ghostex. Each one opens only with its own link.";
const BRANCH: &str = "refs/heads/main";
pub(super) const NOT_OURS: &str = "the repository ghostex-pages is already there and Ghostex did not make it, so it was left alone. Rename it on GitHub, then try again";
const GH_TIMEOUT: Duration = Duration::from_secs(20);
const PUSH_TIMEOUT: Duration = Duration::from_secs(10 * 60);

/// Where the user's pages are.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Site {
    /// The GitHub account.
    pub(super) owner: String,
    /// `https://<account>.github.io/ghostex-pages/`, or the user's own domain.
    pub(super) base: String,
}

impl Site {
    /// The site as a browser names it in a request's `Origin`.
    pub(super) fn origin(base: &str) -> Option<String> {
        let url = url::Url::parse(base).ok()?;
        Some(url.origin().ascii_serialization())
    }
}

/// A page to put online: its folder, the page that opens it, and the locked file.
pub(super) struct NewPage {
    pub(super) id: String,
    pub(super) file: Vec<u8>,
    /// The locked pictures beside it, `p0.bin` and on.
    pub(super) pictures: Vec<Vec<u8>>,
}

/// The GitHub account `gh` is signed in to. BLOCKING.
pub(super) fn signed_in_account() -> Result<String, String> {
    const SIGN_IN: &str = "Needs GitHub. Run gh auth login in a terminal, then open this again.";
    let run = run_gh_full(None, &with_host(&["api", "user", "--jq", ".login"]), GH_TIMEOUT).ok_or(
        "Needs GitHub. Install the GitHub CLI, run gh auth login in a terminal, then open this again.",
    )?;
    if !run.success {
        let signed_out = ["auth login", "HTTP 401", "GH_TOKEN"];
        return Err(
            match signed_out.iter().any(|sign| run.stderr.contains(sign)) {
                true => SIGN_IN.to_string(),
                false => "GitHub can't be reached right now.".to_string(),
            },
        );
    }
    let login = run.stdout;
    // It goes into addresses and arguments.
    let plain = !login.is_empty()
        && login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-');
    plain
        .then_some(login)
        .ok_or_else(|| "GitHub did not say which account is signed in.".to_string())
}

/// Makes the repository and turns GitHub Pages on where that is still to do. BLOCKING.
pub(super) fn prepare(work: &Path) -> Result<Site, String> {
    let owner = signed_in_account()?;
    let name = format!("repos/{owner}/{REPOSITORY}");
    if !is_there(&owner)? {
        gh(&[
            "api",
            "user/repos",
            "-f",
            &format!("name={REPOSITORY}"),
            "-f",
            &format!("description={ABOUT}"),
            "-F",
            "private=false",
            "-F",
            "has_issues=false",
            "-F",
            "has_projects=false",
            "-F",
            "has_wiki=false",
        ])
        .map_err(|error| format!("GitHub did not make the repository {REPOSITORY}: {error}"))?;
    }
    publish(work, &owner, &[], &[])?;
    let pages = format!("{name}/pages");
    let base = gh(&["api", &pages, "--jq", ".html_url"]).or_else(|_| {
        gh(&[
            "api",
            &pages,
            "-f",
            "source[branch]=main",
            "-f",
            "source[path]=/",
            "--jq",
            ".html_url",
        ])
        .map_err(|error| format!("GitHub Pages could not be turned on for {REPOSITORY}: {error}"))
    })?;
    let mut base = base.trim().to_string();
    if !base.ends_with('/') {
        base.push('/');
    }
    // GitHub says http for a site whose Enforce HTTPS is off; its own addresses have both.
    if let Some(rest) = base.strip_prefix("http://") {
        if rest.contains(".github.io/") {
            base = format!("https://{rest}");
        }
    }
    // A browser unlocks a page only on https.
    if !base.starts_with("https://") {
        return Err(format!(
            "Your GitHub Pages address {base} has no https. Turn on Enforce HTTPS in the repository's Pages settings, then try again."
        ));
    }
    Ok(Site { owner, base })
}

/// What GitHub Pages made of a commit.
pub(super) enum Build {
    Going,
    Live,
    Failed(String),
}

/// `late`: any build counts by now, also one of a commit another computer put in place of this one.
/// BLOCKING.
pub(super) fn build_of(owner: &str, commit: &str, late: bool) -> Result<Build, String> {
    let builds = gh(&[
        "api",
        &format!("repos/{owner}/{REPOSITORY}/pages/builds?per_page=20"),
    ])?;
    let builds: Vec<Value> =
        serde_json::from_str(&builds).map_err(|_| "GitHub gave no answer.".to_string())?;
    // Newest first. A later commit still has this one's pages, so its build counts as well, and
    // GitHub may never list a commit that was replaced before it got to it.
    let mine = builds.iter().position(|build| build["commit"] == commit);
    let Some(mine) = mine.or((late && !builds.is_empty()).then_some(0)) else {
        return Ok(Build::Going);
    };
    if builds[..=mine]
        .iter()
        .any(|build| build["status"] == "built")
    {
        return Ok(Build::Live);
    }
    Ok(match builds[0]["status"].as_str() {
        Some("errored") => Build::Failed(
            builds[0]["error"]["message"]
                .as_str()
                .unwrap_or("it gave no reason")
                .to_string(),
        ),
        _ => Build::Going,
    })
}

/// Asks GitHub to put the last commit online again. BLOCKING.
pub(super) fn build_again(owner: &str) {
    let _ = gh(&[
        "api",
        "-X",
        "POST",
        &format!("repos/{owner}/{REPOSITORY}/pages/builds"),
    ]);
}

/// Adds and removes pages in one push and answers with the commit that is on GitHub then. BLOCKING.
pub(super) fn publish(
    work: &Path,
    owner: &str,
    add: &[NewPage],
    remove: &[String],
) -> Result<String, String> {
    let git = Git::new(work, owner)?;
    let mut tries = 0;
    loop {
        tries += 1;
        match git.publish_once(add, remove) {
            // Another computer put a page online meanwhile: once more on top of that.
            Err(error) if tries < 4 && error.contains("stale info") => {}
            done => {
                return done.map_err(|error| {
                    format!("Could not send it to {owner}/{REPOSITORY} on GitHub: {error}")
                })
            }
        }
    }
}

struct Git {
    dir: PathBuf,
    remote: String,
}

impl Git {
    fn new(work: &Path, owner: &str) -> Result<Self, String> {
        let git = Self {
            dir: work.join(format!("{owner}.git")),
            remote: format!("https://github.com/{owner}/{REPOSITORY}.git"),
        };
        super::super::links::private_dir(&git.dir).map_err(|error| error.to_string())?;
        if !git.dir.join("HEAD").is_file() {
            git.run(
                &["init", "--quiet", "--bare", "--template="],
                None,
                GH_TIMEOUT,
            )?;
        }
        Ok(git)
    }

    fn publish_once(&self, add: &[NewPage], remove: &[String]) -> Result<String, String> {
        let listed = self.run(&["ls-remote", "--heads", &self.remote], None, GH_TIMEOUT)?;
        let old = listed
            .lines()
            .filter_map(|line| line.split_once('\t'))
            .find_map(|(commit, branch)| (branch == BRANCH).then_some(commit))
            .unwrap_or_default();
        if old.is_empty() && !listed.is_empty() {
            return Err(NOT_OURS.to_string());
        }
        let mut entries = BTreeMap::new();
        if !old.is_empty() {
            // The other pages' names are enough, so their files stay on GitHub.
            self.run(
                &[
                    "fetch",
                    "--quiet",
                    "--depth=1",
                    "--filter=blob:none",
                    "--no-tags",
                    &self.remote,
                    old,
                ],
                None,
                PUSH_TIMEOUT,
            )?;
            for line in self.run(&["ls-tree", old], None, GH_TIMEOUT)?.lines() {
                if let Some((_, name)) = line.split_once('\t') {
                    entries.insert(name.to_string(), line.to_string());
                }
            }
            if !entries.contains_key(MARKER) {
                return Err(NOT_OURS.to_string());
            }
        }
        let before = entries.clone();
        for (name, content) in [
            (MARKER, format!("{ABOUT}\n")),
            // Without it GitHub runs every file through Jekyll.
            (".nojekyll", String::new()),
            // The same page for an address that is no longer there: it says so, and gives back answers
            // that never went out.
            ("404.html", include_str!("loader.html").to_string()),
            (
                "README.md",
                format!("# {REPOSITORY}\n\n{ABOUT}\n\nGhostex adds and removes the pages here by itself. Delete this repository to take all of them offline.\n"),
            ),
        ] {
            let blob = self.store(content.into_bytes())?;
            entries.insert(name.to_string(), format!("100644 blob {blob}\t{name}"));
        }
        for id in remove {
            entries.remove(id);
        }
        let (loader, frame) = match add.is_empty() {
            true => Default::default(),
            false => (
                self.store(include_bytes!("loader.html").to_vec())?,
                self.store(include_bytes!("frame.html").to_vec())?,
            ),
        };
        for page in add {
            let file = self.store(page.file.clone())?;
            let mut files = format!(
                "100644 blob {frame}\tframe.html\n100644 blob {loader}\tindex.html\n100644 blob {file}\tpage.bin\n"
            );
            for (number, picture) in page.pictures.iter().enumerate() {
                let picture = self.store(picture.clone())?;
                files.push_str(&format!("100644 blob {picture}\tp{number}.bin\n"));
            }
            let folder = self.tree(&files)?;
            entries.insert(
                page.id.clone(),
                format!("040000 tree {folder}\t{}", page.id),
            );
        }
        if entries == before {
            return Ok(old.to_string());
        }
        let lines: String = entries.values().map(|line| format!("{line}\n")).collect();
        let tree = self.tree(&lines)?;
        let commit = self.run(&["commit-tree", &tree, "-m", "Pages"], None, GH_TIMEOUT)?;
        self.run(
            &[
                "push",
                "--quiet",
                &format!("--force-with-lease={BRANCH}:{old}"),
                &self.remote,
                &format!("{commit}:{BRANCH}"),
            ],
            None,
            PUSH_TIMEOUT,
        )?;
        self.forget_files();
        Ok(commit)
    }

    /// The files are on GitHub now. What stays here is thrown away: it is only ever fetched again.
    fn forget_files(&self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }

    fn store(&self, content: Vec<u8>) -> Result<String, String> {
        self.run(&["hash-object", "-w", "--stdin"], Some(content), GH_TIMEOUT)
    }

    fn tree(&self, lines: &str) -> Result<String, String> {
        self.run(
            &["mktree", "--missing"],
            Some(lines.as_bytes().to_vec()),
            GH_TIMEOUT,
        )
    }

    fn run(
        &self,
        args: &[&str],
        input: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<String, String> {
        // Only `gh` answers for GitHub, and none of the user's own hooks runs.
        let hooks = format!("core.hooksPath={}", self.dir.join("no-hooks").display());
        let mut all = vec![
            "-c",
            "credential.helper=",
            "-c",
            "credential.helper=!gh auth git-credential",
            "-c",
            &hooks,
        ];
        all.extend_from_slice(args);
        let mut command = git_command(&self.dir, &all);
        command
            .env("GIT_DIR", &self.dir)
            .env("PATH", crate::managed_tools::run::job_path(&[]))
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GH_PROMPT_DISABLED", "1")
            .env("LC_ALL", "C")
            // The commit is public: neither the user's name nor their address goes into it.
            .env("GIT_AUTHOR_NAME", "Ghostex")
            .env("GIT_AUTHOR_EMAIL", "noreply@localhost")
            .env("GIT_COMMITTER_NAME", "Ghostex")
            .env("GIT_COMMITTER_EMAIL", "noreply@localhost");
        let limits = RunLimits {
            timeout,
            stdin: input,
            stdout: Keep::AtMost(8 * 1024 * 1024),
            stderr: Keep::Tail(4 * 1024),
        };
        let done = run_bounded(command, limits).map_err(|error| match error {
            Unfinished::Start(_) => "git is missing".to_string(),
            _ => "it took too long".to_string(),
        })?;
        if done.status.success() {
            return Ok(String::from_utf8_lossy(&done.stdout).trim().to_string());
        }
        let said = String::from_utf8_lossy(&done.stderr).trim().to_string();
        Err(last_lines(&said))
    }
}

/// `gh` could be set to a company's own GitHub (GH_HOST), and the pages go to github.com.
fn with_host<'a>(args: &[&'a str]) -> Vec<&'a str> {
    [args, &["--hostname", "github.com"]].concat()
}

/// Whether the account has the repository. GitHub answers for a renamed one under its old name too,
/// so the name that comes back counts. BLOCKING.
pub(super) fn is_there(owner: &str) -> Result<bool, String> {
    match gh(&[
        "api",
        &format!("repos/{owner}/{REPOSITORY}"),
        "--jq",
        ".name",
    ]) {
        Ok(name) => Ok(name == REPOSITORY),
        Err(error) if is_missing(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// Whether GitHub said that there is no such thing.
pub(super) fn is_missing(error: &str) -> bool {
    error.contains("HTTP 404")
}

/// `gh`'s answer, or in one line why there is none. BLOCKING.
fn gh(args: &[&str]) -> Result<String, String> {
    let run = run_gh_full(None, &with_host(args), GH_TIMEOUT)
        .ok_or_else(|| "the GitHub CLI gave no answer".to_string())?;
    if run.success {
        return Ok(run.stdout);
    }
    Err(last_lines(&run.stderr))
}

fn last_lines(said: &str) -> String {
    let lines: Vec<&str> = said
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let text = lines[lines.len().saturating_sub(3)..].join(" ");
    text.chars().take(400).collect()
}
