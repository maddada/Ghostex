//! Sentences gxserver sends finished, in English, which the app translates where it draws them.
//!
//! CDXC:Languages 2026-12-24 WHY:
//! gxserver writes one English message for every client, the CLI and the logs, often with a path or
//! a name already in it, so the message itself is no key to look up. [`SENT`] names the ones the app
//! translates, `{name}` standing for what the server filled in; [`tr_sent`] finds the sentence a
//! message was made from. A message that is not on the list shows as it came. The server's text and
//! its line here change together.

use crate::{language, tr, tr_args, Language};

const SENT: &[&str] = &[
    // The selection can be a model, an effort level, or both.
    "The chat option change failed: {message}",
    "The change to {selection} failed: {message}",
    // The same failure sentences appear in the chat, sidebar and Notifications.
    // See gx-chat-core/src/composer/delivery_words.rs.
    "Something went wrong while sending this. Try again.",
    "Ghostex couldn't deliver it.",
    "Ghostex can't tell if this arrived. Check the chat, then send it again if it isn't there.",
    "Ghostex restarted while this message was being sent. Check the chat, then send it again if it isn't there.",
    "This chat was closed somewhere else. Pick another one in the sidebar.",
    "This chat couldn't wake up, so the agent didn't get your message. Try again.",
    "This chat didn't wake up for a day. Send the message again if you still need it.",
    "This chat was closed before the agent got your message. Send it again if you still need it.",
    "The agent isn't running, so it didn't get your message.",
    "The agent didn't take your message. Try again.",
    "Your message is typed in the agent's input box but wasn't sent. Send it from Terminal view.",
    "The agent was busy and couldn't take your message. Try again.",
    "The agent took too long to start and didn't get your message. Try again.",
    "The agent's input box already has other text in it. Send or clear it in Terminal view, then try again.",
    "The agent is waiting for your answer. Answer it, then try again.",
    "A panel is open over the agent's input box. Close it in Terminal view, then try again.",
    "This chat is switching views. Try again in a moment.",
    "Ghostex couldn't see the agent's screen, so nothing was sent. Try again.",
    "Ghostex couldn't restart the agent, so it didn't get your message.",
    "The agent couldn't find its earlier chat, so it didn't get your message.",
    "Sending was stopped. Send the message again if you still need it.",
    "Ghostex was busy and couldn't send this. Try again in a moment.",
    "This coordinator is moving to a new chat. Try again in a moment.",
    "The agent refused your message.",
    "A picture in this message is gone. Add it again, then send.",
    "A picture in this message is over 64 MB. Use a smaller one.",
    "This coordinator moved to a new chat. Send your message there.",
    "Asleep",
    "Closed",
    "Changing model",
    "Account not ready",
    "Waiting for an account",
    "Stopped",
    "Waiting for Retry",
    "Waiting for Continue",
    "Not signed in",
    "Didn’t start",
    "Agent stopped",
    "Hermes updating",
    "Starting",
    "Summarizing chat",
    "Agent working",
    "Unsent text",
    "Needs your answer",
    "Finishing reply",
    "Reading screen",
    "Redrawing screen",
    "Trying to send",
    "Agent not running",
    "Waiting for Start",
    "Paused",
    "Held back",
    "Input box hidden",
    "Sends when this chat wakes up.",
    "Open this chat again to send the message.",
    "Sends when the model changes.",
    "Sends when the agent’s account is ready.",
    "Sends when an account is available.",
    "You stopped this chat at its usage limit. Write to the chat again to send this.",
    "The account didn’t change. Try again or write to the chat to send this.",
    "Press Continue on the usage limit card to send this.",
    "Sign in to send this.",
    "The agent couldn’t start. Start it again to send this.",
    "Restart the agent to send this.",
    "Sends when Hermes finishes updating.",
    "Sends when the agent starts.",
    "Sends when the agent finishes summarizing this chat.",
    "Sends when the agent finishes replying.",
    "There’s unsent text in Terminal view. Send or clear it first.",
    "Answer the agent’s question first.",
    "Ghostex can’t see the agent’s input box yet. It’s checking again.",
    "Ghostex is refreshing the screen before sending.",
    "Ghostex can’t see the agent’s input box. It’s trying to send anyway.",
    "The agent may have stopped or another program may be in front. This sends when the agent is back.",
    "Press Start to send the first message.",
    "This stays at the bottom of the queue until you resume it.",
    "An earlier message wasn’t sent. Retry or remove it to send this one.",
    "The agent’s input box has been hidden for {minutes} minutes. Clear what’s in the way in Terminal view so Ghostex can send this.",
    "The agent has been stopped for {minutes} minutes. Use Full Reload or Sleep and Wake to send this.",
    "A message has waited {minutes} minutes for the agent to restart. Use Full Reload or Sleep and Wake.",
    "A message has waited {minutes} minutes for the agent’s input box. Clear what’s in the way in Terminal view.",
    "Sends when the account changes.",
    "Sends when the dialog in Terminal view closes.",
    "Sends when the agent changes mode.",
    "Sends when the agent is ready.",
    "Ghostex may be restarting. This sends when it’s back.",
    "Ghostex is starting. This sends when it’s ready.",
    "Ghostex is still sending this message. It’s checking again.",
    "Sends when the account is ready.",
    "Sends when {computer} is back.",
    "Sending to {computer}…",
    "Not confirmed",
    "This message left the queue but hasn’t appeared in the chat. Check Terminal view before sending it again.",
    "Open this chat again to send a waiting message.",
    "Answer not sent",
    "This chat was deleted. You can still copy your answer.",
    "Copy answer",
    "Waiting for agent…",
    "Sending to the agent…",
    "Reconnecting to Ghostex… your answers go out as soon as it's back.",
    "Chat",
    "A biology safety check stopped the reply. Pick your old model in the chat box to go back.",
    "A biology safety check stopped the reply.",
    "A biology safety check stopped {model}'s reply. Pick {same} in the chat box to go back.",
    "A biology safety check stopped {model}'s reply.",
    "A cybersecurity safety check stopped the reply. Pick your old model in the chat box to go back.",
    "A cybersecurity safety check stopped the reply.",
    "A cybersecurity safety check stopped {model}'s reply. Pick {same} in the chat box to go back.",
    "A cybersecurity safety check stopped {model}'s reply.",
    "A new chat opens when it is ready. This can take a few minutes.",
    "A safety check stopped a helper",
    "A safety check stopped it as well. Try again, or open a new chat with an empty box.",
    "A safety check stopped the reply",
    "A safety check stopped the reply. Pick your old model in the chat box to go back.",
    "A safety check stopped the reply.",
    "A safety check stopped {model}",
    "A safety check stopped {model}'s reply. Pick {same} in the chat box to go back.",
    "A safety check stopped {model}'s reply.",
    "Connect {name} to all your computers?",
    "Agents can only read through this workspace's connectors for now, and the damaged file is kept as {file}. Set the rules again in Settings > Connectors.",
    "Agents can only read through this workspace's connectors until it can. Check that you can open {path}.",
    "Autopilot is off, on its strictest settings, and the damaged file is kept as {file}. Set it up again in Settings > Autopilot.",
    "Autopilot stays off until it can. Check that you can open {path}.",
    "Autopilot's settings file was damaged",
    "Change your message and send it again. If it is stopped again, start a new chat.",
    "Claude switched to {model}",
    "Codex used another model",
    "Connector rules file was damaged",
    "Continue in a new chat",
    "Could not keep a copy of the message's picture.",
    "Couldn't apply the permission level everywhere",
    "Couldn't bring this chat's work along, so it wasn't restored. Try again, or restart Ghostex if it keeps happening.",
    "Couldn't check for unpushed work. Open it and push its branch, or delete it.",
    "Couldn't check {name} for uncommitted changes, so nothing was deleted. Make sure Git works in its folder, then try again.",
    "Couldn't copy {path} from {computer}. Press Try Again to carry on.",
    "Couldn't download the branch of PR #{number}. Check your internet connection and that Git is signed in to GitHub, then try again.",
    "Couldn't move Ghostex AI to a new chat, so it stays in the old one. Try again, or restart Ghostex if it keeps happening.",
    "Couldn't read Autopilot's settings",
    "Couldn't read the connector rules",
    "Couldn't read the instructions file. Check that you can open {path}, then try again.",
    "Couldn't read the list of projects on this box. Push its work, then start the chat in a new box.",
    "Couldn't read this computer's settings file, so sync has to wait. Check that you can open the file, then try again.",
    "Couldn't read your saved Boosts. Check that you can open {path}, then try again.",
    "Couldn't read {path}. Check that you can open the file, then try again.",
    "Couldn't save Autopilot's settings. Check that you can open {path}, then try again.",
    "Couldn't save Autopilot's settings. Check that your disk isn't full, then try again.",
    "Couldn't save the connector rules. Check that you can open {path}, then try again.",
    "Couldn't save the connector rules. Check that your disk isn't full, then try again.",
    "Couldn't save the sign-ins for your boxes. Check that your disk isn't full, then try again.",
    "Ghostex couldn't tell which permission level is newer, so it kept the lower one. To raise it, open Settings > Agent Permissions.",
    "Ghostex uses the last saved rules until it can. Check that you can open {path}.",
    "Ghostex uses your last saved settings until it can. Check that you can open {path}.",
    "Go back to {model}",
    "Its part of the work may be missing. Check the answer before you use it.",
    "Kept your lower permission level",
    "Model changed from {from} to {model} with {effort} effort",
    "Model changed from {from} to {model}",
    "Model changed to {model}",
    "Nothing was lost. Press Try Again, or restart Ghostex if it keeps happening.",
    "On Windows, the Bot API works only with a GBot on Claude Code. Change the agent {name} runs on in its Profile, then try again.",
    "Open an empty chat",
    "Take {name} out of your computers?",
    "Something earlier in this chat may be the reason. A new chat starts without it.",
    "That phone isn’t paired with this computer any more.",
    "The Bot API works only with a GBot on Claude Code or Codex. Change the agent {name} runs on in its Profile, then try again.",
    "The agent's terminal could not be reached, so nothing was typed.",
    "The chat changed while your message was going out, so nothing was sent. Send it again.",
    "The chat started, but Ghostex couldn't save it on this computer. Keep its link so you can open it again.",
    "The coordinator will work less well. Use at least Sonnet or Terra at High effort; Opus or Sol does best.",
    "The file is over 32 KB, so saving here would cut it. Use Open file to change it.",
    "The first message to a box cannot carry images. Send the text first, then attach images once the box is running.",
    "The last saved rules are back, and the damaged file is kept as {file}. Check them in Settings > Connectors.",
    "The last step was taken back. Everything before it is still there.",
    "The lower level is saved but isn't in effect everywhere yet. Ghostex keeps trying, or restart Ghostex to apply it.",
    "The summary didn't work",
    "The summary was stopped too",
    "This can happen with harmless work. Send a new message, or choose another way.",
    "This file is a link to a place outside the project, or to a file that is gone. Change the real file instead, or replace the link.",
    "This isn’t the change the phone asked for. Nothing was changed.",
    "This message is too long to send at once. Split it into smaller parts, or attach it as a file.",
    "This reply came from {model}, because a safety check flagged your message.",
    "This reply came from {model}.",
    "This would take this computer out. Approve it in Ghostex on {name}.",
    "To sign in, press the sign-in button on the card above the chat box.",
    "Try again",
    "Try again, or open a new chat with an empty box.",
    "Turn off Agent access for {name}?",
    "Turn off Fall back to Easy Connect?",
    "Turn on Agent access for {name}?",
    "Turn on Fall back to Easy Connect?",
    "Update Ghostex there to see if it's in use",
    "Writing the summary…",
    "Your last saved settings are back, and the damaged file is kept as {file}. Check them in Settings > Autopilot.",
    "Your message is back in the chat box. Change it and send it again, or choose another way.",
    "Your organization doesn't allow the model you picked.",
    "Your organization doesn't allow {model}.",
    "Your phone {phone} asked for this. Agent access stays off for that computer.",
    "Your phone {phone} asked for this. Agent access stays off for that computer. Fall back to Easy Connect goes off: your computers then need Tailscale to reach each other.",
    "Your phone {phone} asked for this. Agent access stays off for that computer. Fall back to Easy Connect goes on: your computers then also reach each other while Tailscale is off.",
    "Your phone {phone} asked for this. Agents there and on your other computers can then read, message and start chats on each other.",
    "Your phone {phone} asked for this. Agents there and on your other computers can then read, message and start chats on each other. Fall back to Easy Connect goes off: your computers then need Tailscale to reach each other.",
    "Your phone {phone} asked for this. Agents there and on your other computers can then read, message and start chats on each other. Fall back to Easy Connect goes on: your computers then also reach each other while Tailscale is off.",
    "Your phone {phone} asked for this. Agents there and on your other computers can’t reach each other then.",
    "Your phone {phone} asked for this. All your computers then cut that computer off.",
    "Your phone {phone} asked for this. Your computers then also reach each other while Tailscale is off.",
    "Your phone {phone} asked for this. Your computers then need Tailscale to reach each other.",
    "{computer} was offline for a day.",
    "{count} messages are already waiting. Wait for some to go out, or remove one.",
    "{model} was stopped again",
    "{name} isn’t connected to this computer. Connect it, then approve.",
    "{path} is damaged, and Ghostex couldn't set it aside. Move the file somewhere else, then try again.",
    "{path} is damaged, so the skill is still on for Claude. Repair or remove the file, then try again.",
    // The tries of a failed call as one line (gx-chat-core/src/transcript/api_error_tries.rs).
    "{agent} was busy. Ghostex tried again once.",
    "{agent} was busy. Ghostex tried again {count} times.",
    "{agent} couldn't be reached. Ghostex tried again once.",
    "{agent} couldn't be reached. Ghostex tried again {count} times.",
    "The connection to {agent} dropped. Ghostex tried again once.",
    "The connection to {agent} dropped. Ghostex tried again {count} times.",
    "{agent}'s reply stopped arriving. Ghostex tried again once.",
    "{agent}'s reply stopped arriving. Ghostex tried again {count} times.",
    "{agent}'s service had a problem. Ghostex tried again once.",
    "{agent}'s service had a problem. Ghostex tried again {count} times.",
    "{agent} couldn't answer. Ghostex tried again once.",
    "{agent} couldn't answer. Ghostex tried again {count} times.",
];

/// `message` in the current language when it is one of [`SENT`], else as it came.
pub fn tr_sent(message: &str) -> String {
    if language() == Language::English {
        return message.to_owned();
    }
    if SENT.contains(&message) {
        return tr(message).to_owned();
    }
    // The longest: "A safety check stopped {model}" also fits what a longer sentence says.
    SENT.iter()
        .filter_map(|sentence| Some((sentence, filled_in(sentence, message)?)))
        .max_by_key(|(sentence, _)| sentence.len())
        .map(|(sentence, filled)| tr_args(sentence, &filled))
        .unwrap_or_else(|| message.to_owned())
}

/// What stands in `message` at each `{name}` of `sentence`, or `None` when it is another sentence.
fn filled_in<'a>(sentence: &'a str, message: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let (start, mut places) = sentence.split_once('{')?;
    let mut rest = message.strip_prefix(start)?;
    let mut filled = Vec::new();
    loop {
        let (name, after) = places.split_once('}')?;
        let (words, next) = match after.split_once('{') {
            Some((words, next)) => (words, Some(next)),
            None => (after, None),
        };
        let value = match next {
            Some(_) => rest.split_once(words)?.0,
            None => rest.strip_suffix(words)?,
        };
        if value.is_empty() {
            return None;
        }
        filled.push((name, value));
        match next {
            Some(next) => {
                rest = &rest[value.len() + words.len()..];
                places = next;
            }
            None => return Some(filled),
        }
    }
}
