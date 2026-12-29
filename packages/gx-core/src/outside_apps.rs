//! What an app outside Ghostex may do at each level, in the words the user reads before approving it
//! (the desktop's connect window and Settings > Devices > Apps).
//!
//! CDXC:OutsideApps 2026-12-30 DECISION: the PM for the user: it says in plain words that an app that may send messages can ask chats to do things, also to read files and tell it what is in them. The security review added that a chat can reach other projects.
//! SEE-ALSO: server/src/outside_apps/store.rs (`Level`).

/// `level` as gxserver names it: `look`, `send` or `start`.
pub fn what_it_may(level: &str) -> &'static str {
    match level {
        "send" => "Also send messages to your chats and answer their questions. It can ask your chats to do things, also to read files and tell it what is in them. A chat can also reach other projects. Chats that skip permissions, or that Autopilot answers for, take a message only after your yes; chats on Auto take it right away.",
        "start" => "Also start new chats, which ask you before they do something. It can ask your chats to do things, also to read files and tell it what is in them. A chat can also reach other projects.",
        _ => "See your projects and chats, read their latest messages and your Inbox. What it reads leaves this computer.",
    }
}
