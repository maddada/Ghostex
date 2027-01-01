//! What a submodule without GitHub's branches may send, against a GitHub of this test's own.

use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use super::*;

const MAIN: &str = "1111111111111111111111111111111111111111";

fn git_ok(dir: &Path, args: &[&str]) -> String {
    let mut all = vec!["-c", "user.name=Test", "-c", "user.email=t@ghostex.invalid"];
    all.extend_from_slice(&["-c", "commit.gpgsign=false"]);
    all.extend_from_slice(args);
    let out = Command::new("git")
        .current_dir(dir)
        .args(&all)
        .output()
        .expect("git");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "git {args:?} failed: {said}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Looks real to the check, and is put together here so that this file holds none.
fn key() -> String {
    format!("ghp_{}", "aB3dE5fG7hJ9kL1mN2pQ4rS6tU8vW0xY2zA4")
}

struct Project {
    root: tempfile::TempDir,
    dir: PathBuf,
    lib: PathBuf,
    /// The commit the submodule stands on.
    commit: String,
}

/// A project whose submodule `lib` holds two files with a key and knows no branch of GitHub's.
fn project() -> Project {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("project");
    let lib = dir.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    git_ok(&dir, &["init", "-q", "-b", "main"]);
    git_ok(&lib, &["init", "-q", "-b", "main"]);
    std::fs::write(lib.join("sample.txt"), key()).unwrap();
    std::fs::write(lib.join("other.txt"), format!("other {}", key())).unwrap();
    std::fs::write(lib.join("plain.txt"), "plain").unwrap();
    git_ok(&lib, &["add", "-A"]);
    git_ok(&lib, &["commit", "-qm", "one"]);
    std::fs::write(
        dir.join(".gitmodules"),
        "[submodule \"a lib\"]\n\tpath = lib\n\turl = git@github.com:someone/lib.git\n",
    )
    .unwrap();
    git_ok(&dir, &["add", "-A"]);
    git_ok(&dir, &["commit", "-qm", "one"]);
    let commit = git_ok(&lib, &["rev-parse", "HEAD"]);
    Project {
        root,
        dir,
        lib,
        commit,
    }
}

impl Project {
    fn collect(&self, github: &GitHub) -> Answer<Source> {
        collect(&self.dir, &self.root.path().join("store"), false, github)
    }

    fn refused(&self, github: &GitHub, why: &str) {
        let said = self.collect(github).expect_err("must be refused");
        assert!(said.starts_with("Nothing was sent: "), "{said}");
        assert!(said.contains("lib/sample.txt"), "{said}");
        assert!(said.contains(why), "{said}");
        assert!(!said.contains(&key()), "{said}");
    }
}

/// Answers the question for branches and tags with `tips`, and every compare with `compare`.
fn github(tips: (u16, String), compare: (u16, String)) -> (GitHub, Arc<Mutex<Vec<String>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let asked = Arc::new(Mutex::new(Vec::new()));
    let log = asked.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut request = Vec::new();
            let mut part = [0; 4096];
            // The question for branches ends with an empty packet, a compare with an empty line.
            while !(request.ends_with(b"0000")
                || request.ends_with(b"\r\n\r\n") && request.starts_with(b"GET"))
            {
                match stream.read(&mut part) {
                    Ok(read) if read > 0 => request.extend_from_slice(&part[..read]),
                    _ => break,
                }
            }
            let request = String::from_utf8_lossy(&request).into_owned();
            let (status, body) = if request.starts_with("POST") {
                &tips
            } else {
                &compare
            };
            let limit = if *status == 403 {
                "x-ratelimit-remaining: 0\r\n"
            } else {
                ""
            };
            log.lock().unwrap().push(request);
            let _ = write!(
                stream,
                "HTTP/1.1 {status} Answer\r\n{limit}Connection: close\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
        }
    });
    let github = GitHub {
        site: address.clone(),
        api: address,
    };
    (github, asked)
}

fn tips(lines: &[(&str, &str)]) -> (u16, String) {
    let lines = lines.iter().map(|(commit, name)| {
        let line = format!("{commit} {name}\n");
        format!("{:04x}{line}", line.len() + 4)
    });
    (200, lines.collect::<String>() + "0000")
}

fn only_main() -> (u16, String) {
    tips(&[(MAIN, "HEAD"), (MAIN, "refs/heads/main")])
}

fn compare(status: &str, shared: &str) -> (u16, String) {
    let body = serde_json::json!({"status": status, "merge_base_commit": {"sha": shared}});
    (200, body.to_string())
}

fn not_found() -> (u16, String) {
    (404, r#"{"message":"Not Found"}"#.to_string())
}

#[test]
fn a_commit_a_public_branch_or_tag_points_to_passes() {
    let project = project();
    for at in ["refs/heads/feature", "refs/tags/v1"] {
        let (github, asked) = github(tips(&[(MAIN, "HEAD"), (&project.commit, at)]), not_found());
        project.collect(&github).map(drop).unwrap();
        assert_eq!(asked.lock().unwrap().len(), 1);
    }
    let tag = format!("refs/tags/v1 peeled:{}", project.commit);
    let (github, _) = github(tips(&[(MAIN, "HEAD"), (MAIN, &tag)]), not_found());
    project.collect(&github).map(drop).unwrap();
}

#[test]
fn a_commit_in_the_public_main_branch_passes_and_is_asked_about_once() {
    let project = project();
    let (github, asked) = github(only_main(), compare("behind", &project.commit));
    project.collect(&github).map(drop).unwrap();
    project.collect(&github).map(drop).unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked[0].starts_with("POST /someone/lib.git/git-upload-pack "));
    let question = format!(
        "GET /repos/someone/lib/compare/{MAIN}...{}?",
        project.commit
    );
    assert!(asked[1].starts_with(&question), "{}", asked[1]);
    for request in asked.iter() {
        let request = request.to_lowercase();
        for private in [".txt", "ghp_", "authorization", "cookie"] {
            assert!(!request.contains(private), "{request}");
        }
    }
}

#[test]
fn a_commit_only_here_in_a_fork_or_in_a_pull_request_is_refused() {
    let project = project();
    let pull = tips(&[
        (MAIN, "HEAD"),
        (MAIN, "refs/heads/main"),
        (&project.commit, "refs/pull/1/head"),
    ]);
    for (tips, compare) in [
        (only_main(), not_found()),
        (only_main(), compare("diverged", MAIN)),
        (only_main(), compare("ahead", MAIN)),
        (only_main(), compare("behind", MAIN)),
        (pull, compare("diverged", MAIN)),
    ] {
        project.refused(&github(tips, compare).0, "nothing shows that its commit");
    }
}

#[test]
fn a_changed_or_new_file_is_refused_without_asking() {
    for name in ["sample.txt", "new.txt"] {
        let project = project();
        // Only the file below holds a key, so nothing else can start a question.
        for public in ["sample.txt", "other.txt"] {
            std::fs::write(project.lib.join(public), "no key").unwrap();
        }
        std::fs::write(project.lib.join(name), format!("changed {}", key())).unwrap();
        let (sure, asked) = github(
            tips(&[(&project.commit, "refs/heads/main")]),
            compare("identical", &project.commit),
        );
        let said = project.collect(&sure).map(drop).unwrap_err();
        assert!(said.contains(&format!("lib/{name} holds")), "{said}");
        assert!(asked.lock().unwrap().is_empty());
        // Committed here, it is still nowhere else.
        git_ok(&project.lib, &["add", "-A"]);
        git_ok(&project.lib, &["commit", "-qm", "two"]);
        let said = project
            .collect(&github(only_main(), not_found()).0)
            .map(drop)
            .unwrap_err();
        assert!(said.contains(&format!("lib/{name} holds")), "{said}");
    }
}

#[test]
fn a_changed_file_is_refused_beside_public_ones() {
    let project = project();
    std::fs::write(project.lib.join("sample.txt"), format!("changed {}", key())).unwrap();
    let (github, _) = github(tips(&[(&project.commit, "refs/heads/main")]), not_found());
    let said = project.collect(&github).map(drop).unwrap_err();
    assert!(said.contains("lib/sample.txt holds"), "{said}");
    assert!(!said.contains("other.txt"), "{said}");
}

#[test]
fn the_branch_gitmodules_names_is_asked_about_first() {
    const NAMED: &str = "2222222222222222222222222222222222222222";
    let project = project();
    let branch = [
        "config",
        "-f",
        ".gitmodules",
        "submodule.a lib.branch",
        "own",
    ];
    git_ok(&project.dir, &branch);
    let list = tips(&[(MAIN, "HEAD"), (NAMED, "refs/heads/own")]);
    let (github, asked) = github(list, compare("behind", &project.commit));
    project.collect(&github).map(drop).unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(asked.len(), 2);
    assert!(
        asked[1].contains(&format!("/compare/{NAMED}...")),
        "{}",
        asked[1]
    );
}

#[test]
fn a_private_repository_is_refused() {
    let gone = (401, "Repository not found.".to_string());
    let (github, _) = github(gone, not_found());
    let project = project();
    project.refused(&github, "isn't a public repository");
    // No advice to push may come without this.
    project.refused(
        &github,
        "If it is real, take it out of the submodule's commits",
    );
}

#[test]
fn no_clear_answer_is_refused() {
    let project = project();
    let closed = TcpListener::bind("127.0.0.1:0").unwrap();
    let nobody = format!("http://{}", closed.local_addr().unwrap());
    drop(closed);
    let nobody = GitHub {
        site: nobody.clone(),
        api: nobody,
    };
    project.refused(&nobody, "Check the internet connection");
    let limited = || (403, r#"{"message":"rate limit"}"#.to_string());
    project.refused(&github(only_main(), limited()).0, "Wait up to an hour");
    let broken = || (502, String::new());
    project.refused(&github(broken(), not_found()).0, "no clear answer");
    project.refused(&github(only_main(), broken()).0, "no clear answer");
    let moved = (301, String::new());
    project.refused(&github(moved, not_found()).0, "or it moved");
    let odd = (200, "<html>".to_string());
    project.refused(&github(only_main(), odd.clone()).0, "no clear answer");
    project.refused(&github(odd, not_found()).0, "no clear answer");
    // The commit is in the list, but the list stops early.
    let mut short = tips(&[(&project.commit, "refs/heads/main")]);
    short.1.truncate(short.1.len() - 4);
    project.refused(&github(short, not_found()).0, "no clear answer");
}

#[test]
fn a_submodule_from_another_place_is_refused() {
    let project = project();
    let (github, asked) = github(
        tips(&[(&project.commit, "refs/heads/main")]),
        compare("identical", &project.commit),
    );
    for address in [
        "https://github.com.example.org/someone/lib.git",
        "https://example.org/someone/lib.git",
        "../lib.git",
    ] {
        git_ok(
            &project.dir,
            &[
                "config",
                "-f",
                ".gitmodules",
                "submodule.a lib.url",
                address,
            ],
        );
        project.refused(&github, "only about a full github.com address");
    }
    assert!(asked.lock().unwrap().is_empty());
}

/// Ghostex's own copy of Zed against the real GitHub: `cargo test -- --ignored real_github`.
#[test]
#[ignore = "asks the real GitHub"]
fn real_github_knows_a_published_commit_from_one_of_a_fork() {
    let github = GitHub::default();
    let commit = "f34af196e9f6a2f68cce389d540fc8c3b8454ef2";
    let ask = |address: &str| github.published(address, Some("ghostex"), commit);
    ask("https://github.com/maddada/zed.git").unwrap();
    // GitHub serves the commit there too, because maddada/zed is a fork of it.
    let said = ask("https://github.com/zed-industries/zed.git").unwrap_err();
    assert!(said.contains("nothing shows"), "{said}");
    let said = ask("https://github.com/maddada/no-such-repository").unwrap_err();
    assert!(said.contains("isn't a public repository"), "{said}");
}
