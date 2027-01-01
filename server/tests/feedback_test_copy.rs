//! End-to-end server and CLI test proving test copies (`GHOSTEX_OWNER_KEYS_STORE=file` with an
//! absolute `GHOSTEX_HOME`) never post reports publicly, while normal installs (normal, moved
//! `GHOSTEX_HOME`, Linux without a keyring, WSL, stray key-store env without `GHOSTEX_HOME`) go on
//! sending, and explicit send testing works only against a made-up/local relay address.
//!
//! Runs in its own integration test binary so mutating process-wide environment variables cannot
//! race with any other server test.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;
use std::path::Path;

ghostex_paths::isolate_test_process!("gxserver-int-feedback-test-copy");
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use gxserver_core::feedback::{
    handle_feedback_http_for_test, FEEDBACK_ALLOW_TEST_SEND_ENV, FEEDBACK_COMMENT_ENDPOINT,
    TEST_COPY_FEEDBACK_BLOCKED_CODE,
};
use serde_json::{json, Value};

const RELAY_URL_ENV: &str = "GHOSTEX_FEEDBACK_RELAY_URL";
const OWNER_KEYS_STORE_ENV: &str = ghostex_owner_keys::STORE_VARIABLE;

struct MockRelay {
    url: String,
    feedback_posts: Arc<AtomicUsize>,
    comment_posts: Arc<AtomicUsize>,
    stop: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl MockRelay {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock relay");
        let port = listener.local_addr().expect("mock relay addr").port();
        listener
            .set_nonblocking(true)
            .expect("nonblocking mock relay");
        let feedback_posts = Arc::new(AtomicUsize::new(0));
        let comment_posts = Arc::new(AtomicUsize::new(0));
        let stop = Arc::new(AtomicBool::new(false));
        let feedback_posts_bg = Arc::clone(&feedback_posts);
        let comment_posts_bg = Arc::clone(&comment_posts);
        let stop_bg = Arc::clone(&stop);

        let handle = thread::spawn(move || {
            while !stop_bg.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                        let mut buf = [0u8; 8192];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let request = String::from_utf8_lossy(&buf[..n]);
                        let first_line = request.lines().next().unwrap_or_default();
                        let (status, body) = if first_line.starts_with("GET /v1/health ") {
                            (
                                "200 OK",
                                r#"{"ok":true,"features":["attachments","followUps"]}"#,
                            )
                        } else if first_line.starts_with("POST /v1/feedback ") {
                            feedback_posts_bg.fetch_add(1, Ordering::SeqCst);
                            (
                                "200 OK",
                                r#"{"issueNumber":42,"issueUrl":"https://github.com/maddada/Ghostex/issues/42","followUpToken":"mock-follow-up-token"}"#,
                            )
                        } else if first_line.starts_with("POST /v1/feedback/42/comments ") {
                            comment_posts_bg.fetch_add(1, Ordering::SeqCst);
                            (
                                "200 OK",
                                r#"{"issueNumber":42,"issueUrl":"https://github.com/maddada/Ghostex/issues/42","commentUrl":"https://github.com/maddada/Ghostex/issues/42#issuecomment-1"}"#,
                            )
                        } else {
                            ("404 Not Found", r#"{"error":{"code":"not_found"}}"#)
                        };
                        let response = format!(
                            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = stream.write_all(response.as_bytes());
                        let _ = stream.flush();
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });

        Self {
            url: format!("http://127.0.0.1:{port}"),
            feedback_posts,
            comment_posts,
            stop,
            handle: Some(handle),
        }
    }

    fn total_posts(&self) -> usize {
        self.feedback_posts.load(Ordering::SeqCst) + self.comment_posts.load(Ordering::SeqCst)
    }
}

impl Drop for MockRelay {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

async fn call_feedback(state_dir: &Path, endpoint: &str, params: Value) -> (u16, Value) {
    let body = json!({ "protocolVersion": 1, "params": params });
    handle_feedback_http_for_test(
        state_dir.to_path_buf(),
        endpoint.to_string(),
        "req-test".to_string(),
        &body,
    )
    .await
}

/// A new title each time: the same report again would answer the issue it already has.
fn send_params(dry_run: bool) -> Value {
    static SENT: AtomicUsize = AtomicUsize::new(0);
    json!({
        "app": "desktop",
        "title": format!("Crash report test {}", SENT.fetch_add(1, Ordering::SeqCst)),
        "body": "Synthetic crash report payload for unit test.",
        "crash": {
            "fingerprint": "gxc-0123456789ab",
            "version": "13.10.0",
            "location": "test.rs:1"
        },
        "dryRun": dry_run,
    })
}

fn comment_params(dry_run: bool) -> Value {
    json!({
        "app": "desktop",
        "issue": 42,
        "body": "Follow-up detail for unit test.",
        "followUpToken": "mock-follow-up-token",
        "dryRun": dry_run,
    })
}

fn clear_feedback_env() {
    for key in [
        "GHOSTEX_HOME",
        OWNER_KEYS_STORE_ENV,
        RELAY_URL_ENV,
        FEEDBACK_ALLOW_TEST_SEND_ENV,
        "DBUS_SESSION_BUS_ADDRESS",
        "WSL_DISTRO_NAME",
        "WSL_INTEROP",
    ] {
        std::env::remove_var(key);
    }
}

#[tokio::test]
async fn test_copy_never_posts_publicly_while_real_installs_and_explicit_mock_opt_in_do() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state_dir = temp.path().join("state");
    let test_home = temp.path().join("gxts-home");
    let moved_home = temp.path().join("moved-ghostex-home");
    std::fs::create_dir_all(&state_dir).expect("create state dir");
    std::fs::create_dir_all(&test_home).expect("create test home");
    std::fs::create_dir_all(&moved_home).expect("create moved home");

    let relay = MockRelay::start();

    // 1. Test copy (absolute GHOSTEX_HOME + GHOSTEX_OWNER_KEYS_STORE=file):
    //    never posts to /api/sendFeedback or /api/feedbackComment, even when pointed at a mock.
    clear_feedback_env();
    std::env::set_var("GHOSTEX_HOME", &test_home);
    std::env::set_var(OWNER_KEYS_STORE_ENV, ghostex_owner_keys::FILE_STORE);
    std::env::set_var(RELAY_URL_ENV, &relay.url);

    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 403, "body={body}");
    assert_eq!(body["error"], TEST_COPY_FEEDBACK_BLOCKED_CODE);
    assert_eq!(relay.total_posts(), 0, "test copy must never post");

    // Dry run on a test copy still returns the preview payload without posting.
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(true)).await;
    assert_eq!(status, 200, "body={body}");
    assert_eq!(body["result"]["dryRun"], true);
    assert_eq!(relay.total_posts(), 0);

    // Follow-up comments are blocked on a test copy too.
    let (status, body) =
        call_feedback(&state_dir, FEEDBACK_COMMENT_ENDPOINT, comment_params(false)).await;
    assert_eq!(status, 403, "body={body}");
    assert_eq!(body["error"], TEST_COPY_FEEDBACK_BLOCKED_CODE);
    assert_eq!(relay.total_posts(), 0);

    // Explicit opt-in WITHOUT a made-up address (default real relay or explicit public URL) stays blocked.
    std::env::set_var(FEEDBACK_ALLOW_TEST_SEND_ENV, "1");
    std::env::remove_var(RELAY_URL_ENV);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 403, "body={body}");
    assert_eq!(body["error"], TEST_COPY_FEEDBACK_BLOCKED_CODE);

    std::env::set_var(RELAY_URL_ENV, "https://feedback.ghostex.dev");
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 403, "body={body}");
    assert_eq!(body["error"], TEST_COPY_FEEDBACK_BLOCKED_CODE);
    assert_eq!(relay.total_posts(), 0);

    // Explicit opt-in WITH a made-up/local relay address allows testing the send end-to-end.
    std::env::set_var(RELAY_URL_ENV, &relay.url);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 200, "body={body}");
    assert_eq!(body["result"]["issueNumber"], 42);
    assert_eq!(relay.feedback_posts.load(Ordering::SeqCst), 1);

    let (status, body) =
        call_feedback(&state_dir, FEEDBACK_COMMENT_ENDPOINT, comment_params(false)).await;
    assert_eq!(status, 200, "body={body}");
    assert_eq!(body["result"]["issueNumber"], 42);
    assert_eq!(relay.comment_posts.load(Ordering::SeqCst), 1);

    // 2. Real user environments (never opted in to test send): all continue sending normally.
    // 2a. Normal install (no GHOSTEX_HOME, no GHOSTEX_OWNER_KEYS_STORE).
    clear_feedback_env();
    std::env::set_var(RELAY_URL_ENV, &relay.url);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 200, "normal install failed: {body}");
    assert_eq!(relay.feedback_posts.load(Ordering::SeqCst), 2);

    // 2b. Moved Ghostex folder (custom absolute GHOSTEX_HOME, no GHOSTEX_OWNER_KEYS_STORE).
    clear_feedback_env();
    std::env::set_var("GHOSTEX_HOME", &moved_home);
    std::env::set_var(RELAY_URL_ENV, &relay.url);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 200, "moved GHOSTEX_HOME failed: {body}");
    assert_eq!(relay.feedback_posts.load(Ordering::SeqCst), 3);

    // 2c. Linux without a keyring (unreachable session bus, no GHOSTEX_OWNER_KEYS_STORE).
    clear_feedback_env();
    std::env::set_var(
        "DBUS_SESSION_BUS_ADDRESS",
        "unix:path=/nonexistent/no-keyring-bus",
    );
    std::env::set_var(RELAY_URL_ENV, &relay.url);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 200, "Linux without keyring failed: {body}");
    assert_eq!(relay.feedback_posts.load(Ordering::SeqCst), 4);

    // 2d. WSL (WSL_DISTRO_NAME + WSL_INTEROP, no GHOSTEX_OWNER_KEYS_STORE).
    clear_feedback_env();
    std::env::set_var("WSL_DISTRO_NAME", "Ubuntu");
    std::env::set_var("WSL_INTEROP", "/run/WSL/1_interop");
    std::env::set_var(RELAY_URL_ENV, &relay.url);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(status, 200, "WSL install failed: {body}");
    assert_eq!(relay.feedback_posts.load(Ordering::SeqCst), 5);

    // 2e. Stray GHOSTEX_OWNER_KEYS_STORE=file without GHOSTEX_HOME never switches off a real install.
    clear_feedback_env();
    std::env::set_var(OWNER_KEYS_STORE_ENV, ghostex_owner_keys::FILE_STORE);
    std::env::set_var(RELAY_URL_ENV, &relay.url);
    let (status, body) = call_feedback(&state_dir, "/api/sendFeedback", send_params(false)).await;
    assert_eq!(
        status, 200,
        "stray GHOSTEX_OWNER_KEYS_STORE without GHOSTEX_HOME failed: {body}"
    );
    assert_eq!(relay.feedback_posts.load(Ordering::SeqCst), 6);

    // 3. CLI (`ghostex feedback send` and `ghostex feedback comment`) also blocks in a test copy
    //    before calling gxserver at all.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let before = relay.total_posts();
        for cli_args in [
            vec![
                "feedback",
                "send",
                "--title",
                "Test CLI send",
                "--body",
                "Should be blocked",
                "--github-user",
                "octocat",
            ],
            vec![
                "feedback",
                "comment",
                "--issue",
                "42",
                "--body",
                "Should be blocked",
                "--token",
                "mock-follow-up-token",
            ],
        ] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_gxserver"))
                .arg0("ghostex")
                .args(&cli_args)
                .env("GHOSTEX_HOME", &test_home)
                .env(OWNER_KEYS_STORE_ENV, ghostex_owner_keys::FILE_STORE)
                .env(RELAY_URL_ENV, &relay.url)
                .env_remove(FEEDBACK_ALLOW_TEST_SEND_ENV)
                .output()
                .expect("run ghostex feedback cli");
            assert!(
                !output.status.success(),
                "expected CLI to fail for {cli_args:?}: stdout={} stderr={}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            let stdout: Value = serde_json::from_slice(&output.stdout).unwrap_or_else(|err| {
                panic!(
                    "expected JSON error on stdout for {cli_args:?}: {err}; raw={}",
                    String::from_utf8_lossy(&output.stdout)
                )
            });
            assert_eq!(stdout["error"], TEST_COPY_FEEDBACK_BLOCKED_CODE);
        }
        assert_eq!(relay.total_posts(), before, "CLI must never post");
    }

    clear_feedback_env();
}
