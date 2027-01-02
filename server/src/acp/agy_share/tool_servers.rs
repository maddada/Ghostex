//! Ends the tool servers `agy` keeps after a chat was closed.
//!
//! CDXC:AgentProviders 2027-01-01 WHY:
//! `agy` starts a chat's command servers (`ghostex tools mcp`, the connectors) for the conversation, but ends them only with itself: measured with agy 1.6.7, they still ran a minute after `session/close`, and every chat that came back added two more. Ended by us, agy takes note of it, the other chats go on, and the same chat gets new ones when it comes back. Each server carries a mark that names the one host it was started for, so no other chat's can be meant.

/// In the environment of every server a chat brings along.
pub(super) const MARK: &str = "GHOSTEX_SHARED_AGENT_CHAT";

/// The mark of one chat host of this sharing program.
pub(super) fn mark_of(host: u64) -> String {
    format!("{}-{host}", std::process::id())
}

/// Ends what `agy` itself still runs for `mark` and waits until it is gone: a chat that comes back
/// with the same servers would otherwise be given the one that is just ending.
pub(super) fn end(agy: u32, mark: &str) {
    let of_chat = || -> Vec<i64> {
        crate::zmx::process_tree_rows_below(&[i64::from(agy)])
            .iter()
            .filter(|row| row.ppid() == i64::from(agy))
            .map(|row| row.pid())
            .filter(|pid| is_marked(*pid, mark))
            .collect()
    };
    for signal in [libc::SIGTERM, libc::SIGKILL] {
        let servers = of_chat();
        if servers.is_empty() {
            return;
        }
        for pid in servers {
            // SAFETY: the mark in its environment just showed that it is a server of this chat.
            unsafe {
                libc::kill(pid as libc::pid_t, signal);
            }
        }
        for _ in 0..50 {
            std::thread::sleep(std::time::Duration::from_millis(40));
            if of_chat().is_empty() {
                return;
            }
        }
    }
}

fn is_marked(pid: i64, mark: &str) -> bool {
    crate::accounts::process_launch(pid).is_some_and(|launch| {
        launch
            .environment
            .iter()
            .any(|(name, value)| name == MARK && value == mark)
    })
}
