//! Issue #462: a remote project's Files view opens a text file outside the project only when the
//! session's own chat links to it (CDXC:Docs 2026-11-07 in server/src/project_docs/chat_file.rs).
//! Driven through `/api/runProjectDocsAction` with a real session and transcript.

use super::*;
use std::fs;

struct Fixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    token: String,
    project_id: String,
    session_id: String,
    other_session_id: String,
    outside: std::path::PathBuf,
}

/// A project, a session whose chat links four files outside it (a log, a binary, an oversized log
/// and one through a different spelling of its folder), and a second session that links nothing.
fn fixture() -> Fixture {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().join("gxserver")));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let project_path = temp.path().join("project");
    let outside = temp.path().join("scratchpad");
    fs::create_dir_all(&project_path).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("dev-8788.log"), "listening on 8788\n").unwrap();
    fs::write(outside.join("secret.log"), "never linked\n").unwrap();
    fs::write(outside.join("core.bin"), [0x7f, b'E', b'L', b'F', 0, 0, 1]).unwrap();
    fs::write(
        outside.join("huge.log"),
        vec![b'x'; crate::project_docs::CHAT_FILE_MAX_BYTES as usize + 10],
    )
    .unwrap();
    fs::write(outside.join("spelled.log"), "same file\n").unwrap();
    let dir = outside.to_string_lossy();
    let reply = format!(
        "The dev server log is `{dir}/dev-8788.log`. The core dump is `{dir}/core.bin` and the full \
         trace is `{dir}/huge.log`. Also see `{dir}/../scratchpad/spelled.log`."
    );
    let transcript = temp.path().join("transcript.jsonl");
    let lines = [
        json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "Where is the log?"}}),
        json!({"type": "assistant", "uuid": "a1", "message": {"role": "assistant", "content": [{"type": "text", "text": reply}]}}),
    ];
    fs::write(
        &transcript,
        lines
            .iter()
            .map(|line| format!("{line}\n"))
            .collect::<String>(),
    )
    .unwrap();
    let empty_transcript = temp.path().join("empty.jsonl");
    fs::write(
        &empty_transcript,
        format!(
            "{}\n",
            json!({"type": "user", "uuid": "u2", "message": {"role": "user", "content": "Hello"}})
        ),
    )
    .unwrap();

    let db = crate::storage::open_gxserver_database(&paths).expect("open db");
    let repository = crate::domain::DomainRepository::new(&db, &state.metadata.server_id);
    let project = repository
        .create_project(
            json!({"name": "Remote", "path": project_path})
                .as_object()
                .unwrap(),
        )
        .expect("project");
    let project_id = project["projectId"].as_str().unwrap().to_string();
    let session = |title: &str, transcript: &std::path::Path| {
        repository
            .create_session(
                json!({
                    "agentId": "claude",
                    "kind": "agent",
                    "projectId": project_id,
                    "runtimeSettings": {"agentName": "claude", "agentSessionPath": transcript},
                    "title": title,
                })
                .as_object()
                .unwrap(),
                true,
            )
            .expect("session")["sessionId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let session_id = session("Linked", &transcript);
    let other_session_id = session("Quiet", &empty_transcript);
    drop(db);
    Fixture {
        _temp: temp,
        state,
        token,
        project_id,
        session_id,
        other_session_id,
        outside,
    }
}

impl Fixture {
    async fn docs(&self, action: &str, session_id: Option<&str>, path: &str) -> Value {
        let mut params = json!({
            "action": action,
            "requestId": "req-1",
            "projectId": self.project_id,
            "path": path,
            "scope": "project",
        });
        if let Some(session_id) = session_id {
            params["sessionId"] = json!(session_id);
        }
        let routed = route_http(
            self.state.clone(),
            rpc_request(
                "/api/runProjectDocsAction",
                &self.token,
                json!({ "params": params }),
            ),
            "docs".to_string(),
        )
        .await;
        assert_eq!(routed.response.status(), StatusCode::OK);
        response_json(routed.response).await["result"].clone()
    }

    fn file(&self, name: &str) -> String {
        self.outside.join(name).to_string_lossy().into_owned()
    }

    /// A session of the project, working in `cwd`, whose chat answers `reply`.
    fn chat(&self, title: &str, cwd: Option<&std::path::Path>, reply: &str) -> String {
        let transcript = self._temp.path().join(format!("{title}.jsonl"));
        let lines = [
            json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": "Pack it."}}),
            json!({"type": "assistant", "uuid": "a1", "message": {"role": "assistant", "content": [{"type": "text", "text": reply}]}}),
        ];
        fs::write(&transcript, lines.map(|line| format!("{line}\n")).concat()).unwrap();
        let mut session = json!({
            "agentId": "claude",
            "kind": "agent",
            "projectId": self.project_id,
            "runtimeSettings": {"agentName": "claude", "agentSessionPath": transcript},
            "title": title,
        });
        if let Some(cwd) = cwd {
            session["cwd"] = json!(cwd);
        }
        let db = crate::storage::open_gxserver_database(&self.state.paths).expect("open db");
        let session = crate::domain::DomainRepository::new(&db, &self.state.metadata.server_id)
            .create_session(session.as_object().unwrap(), true)
            .expect("session");
        session["sessionId"].as_str().unwrap().to_string()
    }
}

#[tokio::test]
async fn a_file_the_chat_links_opens_read_only() {
    let fixture = fixture();
    let log = fixture.file("dev-8788.log");
    let read = fixture.docs("read", Some(&fixture.session_id), &log).await;
    assert_eq!(read["file"]["content"], "listening on 8788\n", "{read}");
    assert_eq!(read["file"]["readOnly"], true);
    assert_eq!(read["file"]["path"], log.as_str());
    assert_eq!(read["requestId"], "req-1");
    let stat = fixture.docs("stat", Some(&fixture.session_id), &log).await;
    assert_eq!(stat["file"]["size"], 18, "{stat}");
}

#[tokio::test]
async fn the_same_file_spelled_another_way_still_opens() {
    let fixture = fixture();
    let read = fixture
        .docs(
            "read",
            Some(&fixture.session_id),
            &fixture.file("spelled.log"),
        )
        .await;
    assert_eq!(read["file"]["content"], "same file\n", "{read}");
}

#[tokio::test]
async fn a_file_the_chat_never_linked_still_opens() {
    let fixture = fixture();
    // Linked by one session, asked for by another: opens anyway (CDXC:Docs 2026-12-10).
    let elsewhere = fixture
        .docs(
            "read",
            Some(&fixture.other_session_id),
            &fixture.file("dev-8788.log"),
        )
        .await;
    assert!(elsewhere.get("file").is_some(), "{elsewhere}");
    // Without a session an absolute path is no Docs path at all, as before.
    let bare = fixture
        .docs("read", None, &fixture.file("dev-8788.log"))
        .await;
    assert!(bare.get("file").is_none(), "{bare}");
    assert!(bare["error"].is_string(), "{bare}");
}

#[tokio::test]
async fn a_linked_binary_or_oversized_file_is_refused() {
    let fixture = fixture();
    for action in ["read", "stat"] {
        let binary = fixture
            .docs(action, Some(&fixture.session_id), &fixture.file("core.bin"))
            .await;
        assert_eq!(
            binary["error"],
            crate::project_docs::CHAT_FILE_NOT_TEXT,
            "{binary}"
        );
        let huge = fixture
            .docs(action, Some(&fixture.session_id), &fixture.file("huge.log"))
            .await;
        assert_eq!(
            huge["error"],
            crate::project_docs::CHAT_FILE_TOO_LARGE,
            "{huge}"
        );
    }
}

#[tokio::test]
async fn a_linked_file_still_cannot_be_written() {
    let fixture = fixture();
    let log = fixture.file("dev-8788.log");
    for action in ["save", "delete", "rename"] {
        let mut params = json!({
            "action": action,
            "requestId": "req-w",
            "projectId": fixture.project_id,
            "sessionId": fixture.session_id,
            "path": log,
            "newPath": "moved.log",
            "content": "overwritten",
        });
        params["scope"] = json!("project");
        let routed = route_http(
            fixture.state.clone(),
            rpc_request(
                "/api/runProjectDocsAction",
                &fixture.token,
                json!({ "params": params }),
            ),
            "docs-write".to_string(),
        )
        .await;
        let body = response_json(routed.response).await;
        assert!(body["result"]["error"].is_string(), "{action}: {body}");
    }
    assert_eq!(fs::read_to_string(&log).unwrap(), "listening on 8788\n");
}

/// Documents and archives outside the project (Q3770 in project_docs/browser_link.rs): what a
/// Download gets a link to, for the phone and for the user's own computers.
struct Downloads {
    fixture: Fixture,
    phone: String,
    agent: String,
    session_id: String,
}

impl Downloads {
    fn new() -> Self {
        use crate::auth::{hash_device_api_token, mint_device_api_token, DeviceTokenEntry};
        let fixture = fixture();
        let keys = fixture.outside.join(".ssh");
        fs::create_dir_all(&keys).unwrap();
        fs::write(keys.join("keys.zip"), "made-up keys").unwrap();
        fs::write(fixture.outside.join("report.zip"), "report").unwrap();
        fs::write(fixture.outside.join("Plan.docx"), "plan").unwrap();
        fs::write(fixture.outside.join("private.zip"), "never linked").unwrap();
        fs::write(fixture.outside.join("tool.py"), "print()").unwrap();
        let dir = fixture.outside.to_string_lossy().into_owned();
        #[cfg(unix)]
        for (link, target) in [("latest.zip", "private.zip"), ("odd.zip", "tool.py")] {
            std::os::unix::fs::symlink(fixture.outside.join(target), fixture.outside.join(link))
                .unwrap();
        }
        let reply = format!(
            "Here are `{dir}/report.zip`, `{dir}/Plan.docx`, `{dir}/tool.py`, `{dir}/latest.zip`, \
             `{dir}/odd.zip` and `{dir}/.ssh/keys.zip`."
        );
        let session_id = fixture.chat("Downloads", None, &reply);
        let phone = mint_device_api_token();
        fixture.state.device_api_tokens.replace_entries([(
            hash_device_api_token(&phone),
            DeviceTokenEntry {
                device_id: Some("phone".to_string()),
                expires_at_ms: None,
            },
        )]);
        let agent = fixture.state.security.session_tokens.mint_session(
            &fixture.project_id,
            &session_id,
            crate::security::SessionRole::Agent,
        );
        Self {
            fixture,
            phone,
            agent,
            session_id,
        }
    }

    /// The link's path, or the reason there is none.
    async fn ask(&self, token: &str, extra: Value, path: &str) -> Result<String, String> {
        let mut params = json!({
            "action": "browserLink",
            "requestId": "req-d",
            "projectId": self.fixture.project_id,
            "sessionId": self.session_id,
            "path": path,
            "download": true,
        });
        let changed = extra.as_object().unwrap().clone();
        params.as_object_mut().unwrap().extend(changed);
        let routed = route_http(
            self.fixture.state.clone(),
            rpc_request(
                "/api/runProjectDocsAction",
                token,
                json!({ "params": params }),
            ),
            "download".to_string(),
        )
        .await;
        let result = response_json(routed.response).await["result"].clone();
        match result["linkPath"].as_str() {
            Some(link) => Ok(link.to_string()),
            None => Err(result["error"].as_str().expect("a reason").to_string()),
        }
    }

    async fn phone(&self, name: &str) -> Result<String, String> {
        let path = self.fixture.file(name);
        self.ask(&self.phone, json!({ "chatOnly": true }), &path)
            .await
    }
}

#[tokio::test]
async fn a_phone_downloads_only_the_documents_and_archives_its_chat_links() {
    let downloads = Downloads::new();
    for name in ["report.zip", "Plan.docx"] {
        let link = downloads.phone(name).await.expect(name);
        assert!(link.ends_with(&format!("/{name}")), "{link}");
        // The link reads that one file and nothing beside it.
        for (asked, status) in [
            (link.clone(), StatusCode::OK),
            (link.replace(name, "private.zip"), StatusCode::NOT_FOUND),
        ] {
            let request = Request::builder().uri(&asked).body(Body::empty()).unwrap();
            let routed =
                route_http(downloads.fixture.state.clone(), request, "read".to_string()).await;
            assert_eq!(routed.response.status(), status, "{asked}");
        }
    }
    use crate::project_docs::BROWSER_LINK_NOT_NAMED;
    let unnamed = Err(BROWSER_LINK_NOT_NAMED.to_string());
    assert_eq!(downloads.phone("private.zip").await, unnamed);
    // Without saying that it is a phone it stays one, and another chat's files stay that chat's.
    let report = downloads.fixture.file("report.zip");
    let private = downloads.fixture.file("private.zip");
    let plain = downloads.ask(&downloads.phone, json!({}), &private).await;
    assert_eq!(plain, unnamed);
    let other = json!({ "sessionId": downloads.fixture.other_session_id });
    let other = downloads.ask(&downloads.phone, other, &report).await;
    assert_eq!(other, unnamed);
    // Set up over SSH alone, the phone calls with the computer's own token.
    let over_ssh = json!({ "chatOnly": true });
    let token = &downloads.fixture.token;
    assert_eq!(downloads.ask(token, over_ssh, &private).await, unnamed);
}

#[tokio::test]
async fn a_download_reaches_no_other_kind_and_no_closed_place() {
    let downloads = Downloads::new();
    // Opening in a browser is not a download, and code is neither.
    let report = downloads.fixture.file("report.zip");
    let open = json!({ "download": false });
    let open = downloads.ask(&downloads.fixture.token, open, &report).await;
    assert_eq!(open, Err("A browser can't show this kind of file.".into()));
    assert!(downloads.phone("tool.py").await.is_err());
    // Keys stay closed although the chat links them, for the phone and for a computer.
    let closed = Err("Files in this folder can't be opened from here.".to_string());
    assert_eq!(downloads.phone(".ssh/keys.zip").await, closed);
    let keys = downloads.fixture.file(".ssh/keys.zip");
    let token = &downloads.fixture.token;
    assert_eq!(downloads.ask(token, json!({}), &keys).await, closed);
    // An agent's own token gets no link, and nobody one to a network address.
    let agent = downloads.ask(&downloads.agent, json!({}), &report).await;
    assert!(agent.is_err(), "{agent:?}");
    for share in [r"\\host\share\a.zip", "//host/share/a.zip"] {
        let share = downloads.ask(token, json!({}), share).await;
        assert_eq!(
            share,
            Err(crate::project_docs::CHAT_FILE_NETWORK_PATH.to_string())
        );
    }
    // The user's own computer gets any file of these kinds.
    let private = downloads.fixture.file("private.zip");
    assert!(downloads.ask(token, json!({}), &private).await.is_ok());
}

#[cfg(unix)]
#[tokio::test]
async fn a_download_is_checked_by_its_real_path() {
    let downloads = Downloads::new();
    let unnamed = Err(crate::project_docs::BROWSER_LINK_NOT_NAMED.to_string());
    assert_eq!(downloads.phone("latest.zip").await, unnamed);
    assert!(downloads.phone("odd.zip").await.is_err());
    let odd = downloads.fixture.file("odd.zip");
    let token = &downloads.fixture.token;
    assert!(downloads.ask(token, json!({}), &odd).await.is_err());
}

/// One check for every way a chat writes a path.
#[cfg(unix)]
#[tokio::test]
async fn one_check_for_every_way_a_chat_writes_a_path() {
    use std::os::unix::fs::symlink;
    let downloads = Downloads::new();
    let fixture = &downloads.fixture;
    let project = fixture._temp.path().join("project");
    let worktree = fixture._temp.path().join("worktree");
    let (sub, shared) = (project.join("sub"), fixture.outside.join("shared"));
    let deep = worktree.join("a/deep");
    for folder in [&sub, &shared, &deep] {
        fs::create_dir_all(folder).unwrap();
    }
    for folder in [&shared, &deep] {
        fs::write(folder.join("notes.zip"), "notes").unwrap();
        symlink(
            fixture.outside.join("private.zip"),
            folder.join("latest.zip"),
        )
        .unwrap();
    }
    symlink(&shared, project.join("shared")).unwrap();
    let project = project.to_string_lossy();
    let spellings = [
        (&sub, "shared".to_string()),
        (&sub, ".../shared".to_string()),
        (&sub, format!("{project}/.../shared")),
        (&worktree, ".../deep".to_string()),
    ];
    for (index, (cwd, folder)) in spellings.iter().enumerate() {
        let reply = format!("Here: [notes]({folder}/notes.zip), [latest]({folder}/latest.zip).");
        let chat = fixture.chat(&format!("Spelling {index}"), Some(cwd), &reply);
        let ask = async |name: &str| {
            let phone = json!({ "chatOnly": true, "sessionId": chat });
            let path = format!("{folder}/{name}");
            downloads.ask(&downloads.phone, phone, &path).await
        };
        let notes = ask("notes.zip").await;
        assert!(notes.is_ok(), "{folder}: {notes:?}");
        let unnamed = Err(crate::project_docs::BROWSER_LINK_NOT_NAMED.to_string());
        assert_eq!(ask("latest.zip").await, unnamed, "{folder}");
        let both = format!("{reply} It is `{}`.", fixture.file("private.zip"));
        let both = fixture.chat(&format!("Both {index}"), Some(cwd), &both);
        let phone = json!({ "chatOnly": true, "sessionId": both });
        let latest = format!("{folder}/latest.zip");
        let latest = downloads.ask(&downloads.phone, phone, &latest).await;
        assert!(latest.is_ok(), "{folder}: {latest:?}");
    }
}
