//! What nobody can see by hand: that a report is neither lost nor posted twice when the relay is full,
//! the answer gets lost or gxserver stops in the middle.

use super::*;

const NO_IDS: &str = r#"{"features":["attachments","followUps"]}"#;
const WITH_IDS: &str = r#"{"features":["attachments","followUps","submissionIds"]}"#;

fn entry(state: State) -> Entry {
    Entry {
        id: "cut-off".to_string(),
        submission_id: "gxfs_00000000000000000000000000000000".to_string(),
        follow_up_on: None,
        title: "Sidebar freezes".to_string(),
        text_key: "key".to_string(),
        created_at_ms: now_ms(),
        state,
    }
}

/// A relay on this computer: answers `/v1/health` with `health` and each post with the next of
/// `answers`; an empty answer drops the connection after the post arrived.
struct Relay {
    url: String,
    posts: Arc<Mutex<Vec<Value>>>,
}

fn relay(health: &'static str, answers: Vec<(u16, &'static str)>) -> Relay {
    use std::io::{BufRead as _, BufReader, Read as _};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let url = format!("http://{}", listener.local_addr().expect("address"));
    let posts = Arc::new(Mutex::new(Vec::new()));
    let seen = posts.clone();
    std::thread::spawn(move || {
        let mut answers = answers.into_iter();
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut first = String::new();
            let _ = reader.read_line(&mut first);
            let mut length = 0;
            loop {
                let mut line = String::new();
                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                    length = value.trim().parse().unwrap_or(0);
                }
            }
            let mut body = vec![0; length];
            let _ = reader.read_exact(&mut body);
            let (status, answer) = if first.starts_with("GET") {
                (200, health)
            } else {
                seen.lock()
                    .unwrap()
                    .push(serde_json::from_slice(&body).unwrap_or_default());
                answers.next().unwrap_or((500, ""))
            };
            if !answer.is_empty() {
                let _ = write!(
                    reader.into_inner(),
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}",
                    answer.len()
                );
            }
        }
    });
    Relay { url, posts }
}

const FILED: &str =
    r#"{"issueNumber":42,"issueUrl":"https://github.com/maddada/Ghostex/issues/42"}"#;
const FULL: &str =
    r#"{"error":{"code":"rate_limited","limit":"daily_global","retryAfterSeconds":3600}}"#;

fn report() -> NewPost {
    NewPost {
        follow_up_on: None,
        title: "Sidebar freezes".to_string(),
        payload: json!({ "title": "Sidebar freezes", "body": "It stops.", "images": [] }),
    }
}

/// Makes what waits due now.
fn let_time_pass(state_dir: &Path) {
    for mut entry in read_all(state_dir) {
        if let State::Waiting { next_try_ms, .. } = &mut entry.state {
            *next_try_ms = 0;
            write(state_dir, &entry).unwrap();
        }
    }
}

fn with_relay<T>(relay: &Relay, run: impl FnOnce(&Path) -> T) -> T {
    // The relay's address is read from the environment, so these run one after the other.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    let _guard = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let folder = tempfile::tempdir().unwrap();
    std::env::set_var("GHOSTEX_FEEDBACK_RELAY_URL", &relay.url);
    std::env::set_var("GHOSTEX_FEEDBACK_ALLOW_TEST_SEND", "1");
    let result = run(folder.path());
    std::env::remove_var("GHOSTEX_FEEDBACK_RELAY_URL");
    std::env::remove_var("GHOSTEX_FEEDBACK_ALLOW_TEST_SEND");
    result
}

#[test]
fn a_full_day_keeps_the_report_and_it_goes_out_once_there_is_room() {
    let relay = relay(NO_IDS, vec![(429, FULL), (201, FILED)]);
    with_relay(&relay, |dir| {
        let Outcome::Waiting(answer) = send_or_keep(dir, report()) else {
            panic!("it should wait");
        };
        assert!(answer["message"]
            .as_str()
            .unwrap()
            .contains("by itself after"));
        // The same text again is the same report.
        assert!(matches!(send_or_keep(dir, report()), Outcome::Waiting(_)));
        assert!(sweep(dir).is_none(), "not due yet");
        assert_eq!(relay.posts.lock().unwrap().len(), 1);

        let_time_pass(dir);
        assert!(sweep(dir).is_some());
        let listed = list(dir);
        assert_eq!(listed["reports"][0]["status"], "sent");
        assert_eq!(listed["reports"][0]["issueNumber"], 42);
        let id = listed["reports"][0]["id"].as_str().unwrap();
        assert!(!request_file(dir, id).exists(), "the text is erased");
        assert!(sweep(dir).is_none());
        let posts = relay.posts.lock().unwrap();
        assert_ne!(posts[0]["submissionId"], json!(id), "it is not shown");
        assert_eq!(posts.len(), 2);
        assert_eq!(posts[0]["submissionId"], posts[1]["submissionId"]);
    });
}

#[test]
fn a_lost_answer_is_repeated_only_to_a_relay_that_knows_the_report() {
    let old = relay(NO_IDS, vec![(201, "")]);
    with_relay(&old, |dir| {
        assert!(matches!(send_or_keep(dir, report()), Outcome::Waiting(_)));
        let_time_pass(dir);
        assert!(sweep(dir).is_none());
        assert_eq!(old.posts.lock().unwrap().len(), 1, "never posted again");
        assert_eq!(list(dir)["reports"][0]["status"], "waiting", "and not lost");
    });
    let new = relay(WITH_IDS, vec![(201, ""), (201, FILED)]);
    with_relay(&new, |dir| {
        assert!(matches!(send_or_keep(dir, report()), Outcome::Waiting(_)));
        let_time_pass(dir);
        assert!(sweep(dir).is_some());
        let posts = new.posts.lock().unwrap();
        assert_eq!(posts[0]["submissionId"], posts[1]["submissionId"]);
    });
}

#[test]
fn a_try_cut_off_by_a_restart_counts_as_one_that_may_have_arrived() {
    let relay = relay(NO_IDS, vec![]);
    with_relay(&relay, |dir| {
        let cut_off = entry(State::Sending {
            at_ms: now_ms(),
            unsure: None,
        });
        write_file(&request_file(dir, &cut_off.id), &report().payload).unwrap();
        write(dir, &cut_off).unwrap();
        assert!(sweep(dir).is_none());
        assert_eq!(relay.posts.lock().unwrap().len(), 0);
        assert!(matches!(
            read_all(dir)[0].state,
            State::Waiting {
                unsure: Some(Unsure { tries: 1, .. }),
                ..
            }
        ));
    });
}

#[test]
fn a_cancelled_report_never_goes_out_and_hands_its_text_back() {
    let relay = relay(NO_IDS, vec![(429, FULL)]);
    with_relay(&relay, |dir| {
        send_or_keep(dir, report());
        let id = read_all(dir)[0].id.clone();
        assert_eq!(cancel(dir, &id).unwrap()["body"], "It stops.");
        assert!(cancel(dir, &id).is_err());
        assert!(sweep(dir).is_none());
        assert_eq!(fs::read_dir(dir.join(FOLDER)).unwrap().count(), 0);
        assert_eq!(relay.posts.lock().unwrap().len(), 1);
    });
}

#[test]
fn a_refused_text_is_not_kept_or_repeated() {
    let relay = relay(
        NO_IDS,
        vec![(
            400,
            r#"{"error":{"code":"invalid_request","message":"no"}}"#,
        )],
    );
    with_relay(&relay, |dir| {
        assert!(matches!(send_or_keep(dir, report()), Outcome::Refused(_)));
        assert!(read_all(dir).is_empty());
    });
}

#[test]
fn an_unclear_report_is_tried_a_few_times_and_then_said() {
    const REFUSED: &str = r#"{"error":{"code":"unauthorized","message":"no"}}"#;
    let mut answers = vec![(401, REFUSED); 20];
    answers.insert(0, (201, ""));
    let relay = relay(WITH_IDS, answers);
    with_relay(&relay, |dir| {
        send_or_keep(dir, report());
        for _ in 0..15 {
            let_time_pass(dir);
            sweep(dir);
        }
        assert_eq!(relay.posts.lock().unwrap().len(), 5);
        let listed = list(dir);
        assert_eq!(listed["reports"][0]["status"], "refused");
        let id = listed["reports"][0]["id"].as_str().unwrap().to_string();
        assert_eq!(cancel(dir, &id).unwrap()["mayBePosted"], true);
    });
}

#[test]
fn an_unclear_report_is_not_posted_once_the_relay_may_have_forgotten_it() {
    let relay = relay(WITH_IDS, vec![(201, FILED)]);
    with_relay(&relay, |dir| {
        let old = entry(State::Sending {
            at_ms: now_ms() - UNSURE_SENT_FOR_MS - 1_000,
            unsure: None,
        });
        write_file(&request_file(dir, &old.id), &report().payload).unwrap();
        write(dir, &old).unwrap();
        assert!(matches!(
            sweep(dir).unwrap().state,
            State::Refused {
                may_be_posted: true,
                ..
            }
        ));
        assert!(relay.posts.lock().unwrap().is_empty());
    });
}

#[test]
fn a_text_that_is_gone_ends_the_report_and_one_left_behind_is_removed() {
    let relay = relay(NO_IDS, vec![(429, FULL)]);
    with_relay(&relay, |dir| {
        send_or_keep(dir, report());
        let id = read_all(dir)[0].id.clone();
        fs::remove_file(request_file(dir, &id)).unwrap();
        fs::write(request_file(dir, "left"), "{}").unwrap();
        fs::write(dir.join(FOLDER).join("cut-off.tmp"), "{}").unwrap();
        let_time_pass(dir);
        assert!(matches!(
            sweep(dir).unwrap().state,
            State::Refused {
                may_be_posted: false,
                ..
            }
        ));
        assert!(!request_file(dir, "left").exists());
        assert!(!dir.join(FOLDER).join("cut-off.tmp").exists());
        assert_eq!(relay.posts.lock().unwrap().len(), 1);
    });
}

#[test]
fn cancelling_a_report_that_went_out_meanwhile_answers_its_issue() {
    let relay = relay(NO_IDS, vec![(429, FULL), (201, FILED)]);
    with_relay(&relay, |dir| {
        send_or_keep(dir, report());
        let id = read_all(dir)[0].id.clone();
        dismiss(dir, &id);
        assert_eq!(read_all(dir).len(), 1, "only a sent one is cleared");
        let_time_pass(dir);
        sweep(dir);
        let answer = cancel(dir, &id).unwrap();
        assert_eq!(answer["status"], "sent");
        assert!(answer["issueUrl"].is_string());
        assert_eq!(list(dir)["reports"][0]["status"], "sent");
        dismiss(dir, &id);
        assert!(cancel(dir, &id).is_err());
    });
}

/// The same text comes again while its first try runs, and that second sender goes away with "it waits".
#[test]
fn a_report_somebody_was_told_waits_is_kept_and_told_however_its_try_ends() {
    const REFUSED: &str = r#"{"error":{"code":"unauthorized","message":"no"}}"#;
    for (answer, status) in [((401, REFUSED), "refused"), ((201, FILED), "sent")] {
        let relay = relay(NO_IDS, vec![answer]);
        with_relay(&relay, |dir| {
            let first = entry(State::Sending {
                at_ms: now_ms(),
                unsure: None,
            });
            let first = Entry {
                text_key: text_key(&report()),
                ..first
            };
            write_file(&request_file(dir, &first.id), &report().payload).unwrap();
            write(dir, &first).unwrap();
            shared().running.insert(first.id.clone());
            assert!(matches!(send_or_keep(dir, report()), Outcome::Waiting(_)));
            let (_, promised) = attempt(dir, first, Some(report().payload));
            assert!(promised);
            assert_eq!(list(dir)["reports"][0]["status"], status);
            assert!(sweep(dir).is_some(), "the user is told");
            assert!(sweep(dir).is_none(), "once");
            assert_eq!(relay.posts.lock().unwrap().len(), 1);
        });
    }
}
