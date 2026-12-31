//! A sent message reaches the open chat as soon as the agent wrote it down, not at the next full
//! round (`session_chat_follower/expected.rs`).

use super::*;

fn user_line(id: &str, text: &str) -> String {
    json!({
        "type": "user",
        "uuid": id,
        "sessionId": "cccccccc-1111-2222-3333-444444444444",
        "timestamp": "2026-12-31T04:00:00.000Z",
        "message": { "role": "user", "content": text },
    })
    .to_string()
}

struct Followed {
    path: PathBuf,
    stream: Arc<SessionChatStream>,
    frames: Arc<std::sync::Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Followed {
    /// A chat followed with a full round only every minute.
    async fn start() -> Self {
        let path = write_temp_transcript(&[&user_line("u1", "FIRST")]);
        let stream = Arc::new(SessionChatStream::new());
        let frames: Arc<std::sync::Mutex<Vec<Value>>> = Arc::default();
        let emit: SessionChatFrameEmitter = {
            let frames = frames.clone();
            Arc::new(move |frame| frames.lock().expect("frames").push(frame))
        };
        let config = SessionChatFollowerConfig {
            project_id: "P1".to_string(),
            session_id: "S1".to_string(),
            agent: Some("claude".to_string()),
            agent_session_id: Some("cccccccc-1111-2222-3333-444444444444".to_string()),
            agent_session_path: Some(path.to_string_lossy().into_owned()),
            limit: 50,
            protocol_version: 1,
            server_id: "test-server".to_string(),
            state_reader: None,
            options_reader: None,
            options_change_watch: None,
            screen_change_watch: None,
            queue_reader: None,
            successor_hooks: None,
            notice_publisher: None,
            tuning: SessionChatFollowerTuning {
                reconcile_interval: Duration::from_secs(60),
                ..SessionChatFollowerTuning::default()
            },
        };
        let task = tokio::spawn(run_session_chat_follower(
            config,
            stream.clone(),
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(SessionChatFollowerHeartbeat::new()),
            emit,
        ));
        let followed = Self {
            path,
            stream,
            frames,
            task,
        };
        assert!(followed.shows("FIRST", 5_000).await, "the chat opens");
        followed
    }

    fn write(&self, id: &str, text: &str) {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .open(&self.path)
            .expect("the conversation file");
        writeln!(file, "{}", user_line(id, text)).expect("a line");
    }

    async fn shows(&self, text: &str, within_ms: u64) -> bool {
        for _ in 0..=within_ms / 10 {
            let frames = self.frames.lock().expect("frames").clone();
            if frames.iter().any(|frame| frame.to_string().contains(text)) {
                return true;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        false
    }
}

impl Drop for Followed {
    fn drop(&mut self) {
        self.task.abort();
        let _ = fs::remove_file(&self.path);
    }
}

#[tokio::test]
async fn a_sent_message_is_shown_as_soon_as_the_agent_wrote_it_down() {
    let chat = Followed::start().await;
    // Written while the send is still on its way.
    chat.stream.expected().begin();
    chat.write("u2", "SECOND");
    assert!(chat.shows("SECOND", 2_000).await);
    // An agent that takes its time, and a second message close behind.
    chat.stream.expected().begin();
    tokio::time::sleep(Duration::from_millis(400)).await;
    chat.write("u3", "THIRD");
    assert!(chat.shows("THIRD", 2_000).await);
    chat.stream.expected().begin();
    chat.write("u4", "FOURTH");
    assert!(chat.shows("FOURTH", 2_000).await);
}

#[tokio::test]
async fn without_a_send_the_file_waits_for_the_next_full_round() {
    let chat = Followed::start().await;
    chat.write("u2", "SECOND");
    assert!(!chat.shows("SECOND", 700).await);
    // The looks after a send end by themselves.
    chat.stream.expected().begin();
    assert!(chat.shows("SECOND", 2_000).await);
    tokio::time::sleep(Duration::from_millis(4_500)).await;
    chat.write("u3", "THIRD");
    assert!(!chat.shows("THIRD", 700).await);
}
