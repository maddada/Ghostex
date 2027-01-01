//! Messages that failed because their chat's folder was away (a drive that isn't connected) go out
//! once when it is back, and not before.
use super::limit_carry_on::Chat;
use super::*;
use crate::project_folder_problem::send_messages_of_folders_back;
use crate::session_chat_send_wake::stand_in::{self, Daemon};

fn failed(chat: &Chat, id: &str, reason: &str, age: chrono::Duration) {
    let at = (chrono::Utc::now() - age).to_rfc3339();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, errorMessage, createdAt, updatedAt, startupSend, version, paused) VALUES (?1,?2,?3,(SELECT COUNT(*) FROM session_chat_queued_prompts),?1,'failed',?4,?5,?5,1,1,0)",
            rusqlite::params![id, chat.project, chat.session, reason, at],
        )
        .unwrap();
}

fn states(chat: &Chat) -> Vec<(String, String)> {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(
        &db,
        &chat.project,
        &chat.session,
    )
    .queue
    .into_iter()
    .map(|row| (row.id, row.state.to_string()))
    .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn messages_wait_for_their_folder_and_go_out_once_it_is_back() {
    let chat = Chat::new("claude", json!({}));
    stand_in::set(&chat.state, &chat.session, Daemon::default());
    let drive = tempfile::tempdir().unwrap();
    let folder = drive.path().join("it's away");
    let away = folder.display().to_string();
    open_gxserver_database(&chat.state.paths)
        .unwrap()
        .execute(
            "UPDATE sessions SET cwd = ?1 WHERE sessionId = ?2",
            [&away, &chat.session],
        )
        .unwrap();
    let hour = chrono::Duration::hours(1);
    let held = format!("The session cannot be woken: its folder {away} can't be reached.");
    let refused = format!("The session is asleep and cannot be woken (its folder {away} can't be reached because its drive isn't connected), so nothing was sent.");
    failed(&chat, "held", &held, hour);
    failed(&chat, "refused", &refused, hour);
    failed(&chat, "old", &held, hour * 30);
    failed(&chat, "other", "The agent refused the message.", hour);
    let pass = || {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let mounts = crate::project_folder_mounts::mounts();
        let back = [chat.project.clone()].into();
        send_messages_of_folders_back(&chat.state, &db, mounts.as_deref(), &back);
    };
    let all = |held: &str| {
        [
            ("held", held),
            ("refused", held),
            ("old", "failed"),
            ("other", "failed"),
        ]
        .map(|(id, state)| (id.to_string(), state.to_string()))
        .to_vec()
    };

    pass();
    assert_eq!(states(&chat), all("failed"));
    assert!(!folder.exists(), "the missing folder is never created");

    std::fs::create_dir(&folder).unwrap();
    pass();
    pass();
    assert_eq!(states(&chat), all("queued"));
}
