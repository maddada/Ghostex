//! What a chat message does to a Claude input box that is not empty: its own copy is submitted once,
//! anything else is never submitted for it, and a message Claude has is never typed again.

use super::super::test_terminal::{self, TestTerminal};
use super::*;

const MESSAGE: &str = "Please check the release notes for typos before they go out";

struct Chat {
    session: String,
    transcript: std::path::PathBuf,
    _folder: tempfile::TempDir,
}

fn user_row(text: &str) -> String {
    json!({
        "type": "user",
        "uuid": uuid::Uuid::new_v4().to_string(),
        "timestamp": chrono::Utc::now().to_rfc3339(),
        "message": { "role": "user", "content": text },
    })
    .to_string()
}

impl Chat {
    /// A Claude session whose terminal is `terminal`; Enter records the box's `message`.
    fn open(message: &str, mut terminal: TestTerminal) -> Self {
        let folder = tempfile::tempdir().expect("folder");
        let transcript = folder.path().join("conversation.jsonl");
        std::fs::write(
            &transcript,
            format!("{}\n", user_row("an earlier question")),
        )
        .expect("transcript");
        let session = format!("box-{}", uuid::Uuid::new_v4());
        terminal.claude = true;
        terminal.transcript = Some((transcript.clone(), vec![user_row(message)]));
        test_terminal::open(&session, terminal);
        Self {
            session,
            transcript,
            _folder: folder,
        }
    }

    fn outgoing(&self, message: &str) -> OutgoingMessage {
        OutgoingMessage {
            agent: "claude".to_string(),
            text: message.to_string(),
            session: json!({
                "agentId": "claude",
                "runtimeSettings": {
                    "agentName": "claude",
                    "agentSessionPath": self.transcript.to_string_lossy(),
                },
            }),
            project_id: "P".to_string(),
            session_id: self.session.clone(),
            submitted_in_box: Default::default(),
        }
    }

    /// Sends `message` the way the chat does and returns what was written to the terminal.
    async fn send(&self, message: &str) -> (Result<(), SessionChatSendError>, Vec<String>) {
        let mut steps = build_session_chat_message_steps(Some("claude"), message, &[], false);
        steps.insert(
            0,
            SessionChatSendStep::OutgoingMessage(Box::new(self.outgoing(message))),
        );
        let before = self.writes().len();
        crate::session_chat_returned_prompt::record_session_chat_send_started(
            "P",
            &self.session,
            message,
            &[],
        );
        let sent = execute_session_chat_send(
            "P",
            &self.session,
            &self.session,
            "session-chat-message",
            steps,
        )
        .await;
        (sent, self.writes()[before..].to_vec())
    }

    fn writes(&self) -> Vec<String> {
        test_terminal::terminal(&self.session).writes
    }

    fn times_recorded(&self, message: &str) -> usize {
        std::fs::read_to_string(&self.transcript)
            .expect("transcript")
            .lines()
            .filter(|line| line.contains(message))
            .count()
    }
}

fn holding(input: &str) -> TestTerminal {
    TestTerminal {
        input: input.to_string(),
        ..TestTerminal::default()
    }
}

#[tokio::test]
async fn a_box_that_holds_the_message_gets_one_return_and_no_clear() {
    let chat = Chat::open(MESSAGE, holding(MESSAGE));
    let (sent, writes) = chat.send(MESSAGE).await;
    assert_eq!(sent, Ok(()));
    assert_eq!(writes, ["\r"]);
    assert_eq!(chat.times_recorded(MESSAGE), 1);
}

#[tokio::test]
async fn a_message_claude_already_recorded_is_not_sent_again() {
    // The first try typed it, Claude took it late, and its box still shows it.
    let chat = Chat::open(MESSAGE, holding(MESSAGE));
    crate::session_chat_returned_prompt::record_session_chat_send_started(
        "P",
        &chat.session,
        MESSAGE,
        &[],
    );
    let mut rows = std::fs::read_to_string(&chat.transcript).unwrap();
    rows.push_str(&format!("{}\n", user_row(MESSAGE)));
    std::fs::write(&chat.transcript, rows).unwrap();
    let (sent, writes) = chat.send(MESSAGE).await;
    assert_eq!(sent, Ok(()));
    assert!(writes.is_empty(), "{writes:?}");
    assert_eq!(chat.times_recorded(MESSAGE), 1);
}

#[tokio::test]
async fn a_draft_around_the_message_is_never_submitted_for_it() {
    for draft in [
        format!("{MESSAGE} and then"),
        format!("wait. {MESSAGE}"),
        format!("{MESSAGE}\n{MESSAGE}"),
        "[Pasted text #1 +3 lines]".to_string(),
        "[Pasted text #1]".to_string(),
    ] {
        let chat = Chat::open(MESSAGE, holding(&draft));
        let (sent, writes) = chat.send(MESSAGE).await;
        assert_eq!(sent, Ok(()), "{draft}");
        // The clear it always got, then the message typed once and submitted once.
        assert_eq!(writes, ["\u{3}", MESSAGE, "\r"], "{draft}");
        assert_eq!(chat.times_recorded(MESSAGE), 1, "{draft}");
    }
}

#[tokio::test]
async fn a_return_never_follows_an_interrupt_the_box_did_not_act_on() {
    // A Ctrl+C still on its way would empty the box before the Return and lose the message.
    let chat = Chat::open(
        MESSAGE,
        TestTerminal {
            ignores_interrupt: true,
            ..holding("someone else's words")
        },
    );
    let (sent, writes) = chat.send(MESSAGE).await;
    assert_eq!(
        sent.expect_err("not cleared").failure,
        SessionChatSendFailure::ComposerNotCleared
    );
    assert_eq!(writes, ["\u{3}"]);
    assert_eq!(
        test_terminal::terminal(&chat.session).input,
        "someone else's words"
    );
}

#[tokio::test]
async fn a_collapsed_paste_counts_only_when_this_message_was_typed_there() {
    let message = "one\ntwo\nthree\nfour";
    let paste = "[Pasted text #2 +3 lines]";
    let chat = Chat::open("one", holding(paste));
    let outgoing = chat.outgoing(message);
    let screen = test_terminal::capture(&chat.session).unwrap().unwrap();
    crate::session_chat_returned_prompt::record_session_chat_send_started(
        "P",
        &chat.session,
        message,
        &[],
    );
    assert!(!outgoing.is_alone_in("claude", &screen), "nobody typed it");
    crate::session_chat_returned_prompt::record_session_chat_send_typed("P", &chat.session);
    assert!(outgoing.is_alone_in("claude", &screen));
    // The next try of the same message still knows it; another message does not.
    crate::session_chat_returned_prompt::record_session_chat_send_started(
        "P",
        &chat.session,
        message,
        &[],
    );
    assert!(outgoing.is_alone_in("claude", &screen));
    assert!(!chat
        .outgoing("one\ntwo\nthree\nfour\nfive")
        .is_alone_in("claude", &screen));
    let (sent, writes) = chat.send(message).await;
    assert_eq!(sent, Ok(()));
    assert_eq!(writes, ["\r"]);
}

#[tokio::test]
async fn claudes_example_in_a_theme_colour_is_not_cleared_but_the_same_words_typed_are() {
    let example = "\u{1b}[38;2;138;111;60mTry \"fix lint errors\"\u{1b}[0m";
    let empty = TestTerminal {
        claude_example: example.to_string(),
        ..TestTerminal::default()
    };
    let chat = Chat::open(MESSAGE, empty.clone());
    let (sent, writes) = chat.send(MESSAGE).await;
    assert_eq!(sent, Ok(()));
    assert_eq!(writes, [MESSAGE, "\r"]);

    let chat = Chat::open(
        MESSAGE,
        TestTerminal {
            input: "Try \"fix lint errors\"".to_string(),
            ..empty
        },
    );
    let (sent, writes) = chat.send(MESSAGE).await;
    assert_eq!(sent, Ok(()));
    assert_eq!(writes, ["\u{3}", MESSAGE, "\r"]);
}
