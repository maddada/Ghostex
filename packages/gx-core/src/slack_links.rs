//! Links to a Slack message, thread or channel, and the address the Slack app opens them by.
//!
//! CDXC:Browser 2027-01-01 DECISION:
//! User: "if user clicks on slack link in ghostex it should open in the slack app if possible not in the browser (right click should still allow internal/external browser of course)". On for everyone, "On, without a switch". The app wants the workspace's ID, which a copied link leaves out: "i think we need to detect and save it for a workspace", so Ghostex keeps an ID wherever it sees one and asks once, at the first click, only for a workspace it never saw. Without the Slack app, and for every other link, nothing changes.
//!
//! CDXC:Browser 2027-01-01 WHY:
//! A link's text is an agent's or a stranger's, and a click on it starts another app without asking (every other app's link asks first: CDXC:Navigation 2026-11-05 in session_chat/runnable_links.rs). So only exact slack.com hosts count, and the app's address is put together from IDs made of letters and digits, never from the link's own text. A learned ID can be wrong, since chat text teaches it too. Then Slack says it doesn't know that workspace, and nothing else happens: what the user pasted always wins, and two different IDs for one workspace make Ghostex ask.
//! SEE-ALSO: apps/desktop/src/app/slack_links.rs (the desktop), src/links/slackLink.ts in the phone app (the same rules).

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

const MAX_LINK_BYTES: usize = 2048;
/// Longer texts are not looked through.
const MAX_TEXT_BYTES: usize = 1024 * 1024;
const MAX_OPENED: usize = 200;
const MAX_WORKSPACES: usize = 500;
/// How close an ID stands to its workspace's address in an answer of Slack.
const NEAR_BYTES: usize = 400;

const APP_HOST: &str = "app.slack.com";
/// Slack's own sites, which are no workspace.
const NO_WORKSPACE: &[&str] = &[
    "api", "app", "edgeapi", "files", "hooks", "my", "status", "wss", "www",
];

/// Whose channel a link names: a workspace by its name, or by the ID the app wants.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Of {
    Workspace(String),
    Team(String),
}

/// A link to a message, thread or channel. It holds only checked names and IDs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlackLink {
    of: Of,
    channel: String,
    /// `1700000000.123456`.
    message: Option<String>,
}

impl SlackLink {
    /// Reads `https://<name>.slack.com/archives/<channel>[/p<digits>]` and
    /// `https://app.slack.com/client/<team>/<channel>`; `None` for everything else.
    pub fn parse(link: &str) -> Option<Self> {
        let link = link.trim();
        if link.len() > MAX_LINK_BYTES || !link.is_ascii() {
            return None;
        }
        let (host, rest) = without_https(link)?.split_once('/')?;
        let host = host.to_ascii_lowercase();
        let (path, query) = match rest.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (rest, None),
        };
        let parts: Vec<&str> = path.strip_suffix('/').unwrap_or(path).split('/').collect();
        if host == APP_HOST {
            return match (parts.as_slice(), query) {
                (["client", team, channel], None) if is_team(team) && is_channel(channel) => {
                    Some(Self {
                        of: Of::Team(team.to_string()),
                        channel: channel.to_string(),
                        message: None,
                    })
                }
                _ => None,
            };
        }
        let name = workspace_of_host(&host)?;
        if query.is_some_and(|query| !only_names_a_thread(query)) {
            return None;
        }
        let (channel, message) = match parts.as_slice() {
            ["archives", channel] => (channel, None),
            ["archives", channel, message] => (channel, Some(message_time(message)?)),
            _ => return None,
        };
        is_channel(channel).then(|| Self {
            of: Of::Workspace(name.to_string()),
            channel: channel.to_string(),
            message,
        })
    }

    /// The workspace's name, for a link that does not hold its ID.
    pub fn workspace(&self) -> Option<&str> {
        match &self.of {
            Of::Workspace(name) => Some(name),
            Of::Team(_) => None,
        }
    }

    /// The address the Slack app opens, once the workspace's ID is known.
    pub fn app_address(&self, workspaces: &SlackWorkspaces) -> Option<String> {
        let team = match &self.of {
            Of::Team(team) => team,
            Of::Workspace(name) => workspaces.known.get(name)?.team.as_ref()?,
        };
        let mut address = format!("slack://channel?team={team}&id={}", self.channel);
        if let Some(message) = &self.message {
            address.push_str("&message=");
            address.push_str(message);
        }
        Some(address)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Workspace {
    team: Option<String>,
    pasted: bool,
    /// Two IDs were seen for it, so only the user can say which one it is.
    disputed: bool,
    asked: bool,
}

/// The IDs Ghostex knows, by workspace name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SlackWorkspaces {
    known: BTreeMap<String, Workspace>,
    /// Channels seen in links, newest last. One seen with a name and with an ID ties the two.
    channels: Vec<(String, Of)>,
}

impl SlackWorkspaces {
    /// Remembers a link, and learns its workspace's ID when another link to the same channel has
    /// the other half.
    pub fn see(&mut self, link: &SlackLink) {
        let seen = (link.channel.clone(), link.of.clone());
        if self.channels.contains(&seen) {
            return;
        }
        if self.channels.len() >= MAX_OPENED {
            self.channels.remove(0);
        }
        self.channels.push(seen);
        let (mut names, mut teams) = (Vec::new(), Vec::new());
        for (channel, of) in &self.channels {
            if *channel == link.channel {
                match of {
                    Of::Workspace(name) => names.push(name.clone()),
                    Of::Team(team) => teams.push(team.clone()),
                }
            }
        }
        // A channel two workspaces share doesn't say which of them the ID is of.
        if let ([name], [team]) = (names.as_slice(), teams.as_slice()) {
            self.learn(name, team);
        }
    }

    /// Looks through a chat's text: its Slack links, and answers of Slack that hold a workspace's
    /// address and its `team_id` side by side.
    pub fn learn_from_text(&mut self, text: &str) {
        if text.len() > MAX_TEXT_BYTES || !text.contains("slack.com") {
            return;
        }
        // An answer's JSON is often written with its slashes and quotes escaped.
        let text = text
            .replace("\\\\/", "/")
            .replace("\\/", "/")
            .replace("\\\"", "\"");
        let mut addresses: Vec<(usize, String)> = Vec::new();
        for (at, _) in text.match_indices("https://") {
            let rest = &text[at..];
            let end = rest.find(ends_link).unwrap_or(rest.len());
            let link = rest[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_', '~']);
            if let Some(link) = SlackLink::parse(link) {
                self.see(&link);
            }
            if let Some(name) = workspace_of_address(link) {
                addresses.push((at, name));
            }
        }
        const KEY: &str = "\"team_id\"";
        for (at, _) in text.match_indices(KEY) {
            let Some(team) = quoted_value(&text[at + KEY.len()..]).filter(|team| is_team(team))
            else {
                continue;
            };
            let from = addresses.partition_point(|(place, _)| place + NEAR_BYTES < at);
            let mut near = addresses[from..]
                .iter()
                .take_while(|(place, _)| *place < at + NEAR_BYTES)
                .map(|(_, name)| name);
            if let Some(name) = near.next() {
                if near.all(|other| other == name) {
                    self.learn(name, team);
                }
            }
        }
    }

    /// Every text in `value`, as [`Self::learn_from_text`].
    pub fn learn_from_value(&mut self, value: &Value) {
        match value {
            Value::String(text) => self.learn_from_text(text),
            Value::Array(values) => values.iter().for_each(|value| self.learn_from_value(value)),
            Value::Object(fields) => fields
                .values()
                .for_each(|value| self.learn_from_value(value)),
            _ => {}
        }
    }

    fn learn(&mut self, name: &str, team: &str) {
        if !self.known.contains_key(name) && self.known.len() >= MAX_WORKSPACES {
            return;
        }
        let workspace = self.known.entry(name.to_string()).or_default();
        if workspace.pasted || workspace.disputed {
            return;
        }
        match &workspace.team {
            Some(had) if had == team => {}
            Some(_) => {
                workspace.team = None;
                workspace.disputed = true;
                workspace.asked = false;
            }
            None => workspace.team = Some(team.to_string()),
        }
    }

    /// Keeps the ID in `text`, the address of `name` the user copied from Slack in the browser.
    /// `false` when it is no such address.
    pub fn paste(&mut self, name: &str, text: &str) -> bool {
        let Some(team) = team_of_pasted_address(text).filter(|_| is_workspace_name(name)) else {
            return false;
        };
        let workspace = Workspace {
            team: Some(team.to_string()),
            pasted: true,
            disputed: false,
            asked: true,
        };
        self.known.insert(name.to_string(), workspace);
        true
    }

    /// Whether to ask the user for the ID of `name` now: once, and only while it is not known.
    pub fn take_question(&mut self, name: &str) -> bool {
        let workspace = self.known.entry(name.to_string()).or_default();
        workspace.team.is_none() && !std::mem::replace(&mut workspace.asked, true)
    }

    /// The next click on a link of `name` may ask again: the user chose Open in Slack.
    pub fn ask_again(&mut self, name: &str) {
        if let Some(workspace) = self.known.get_mut(name) {
            workspace.asked = false;
        }
    }

    pub fn to_value(&self) -> Value {
        let workspaces: Map<String, Value> = (self.known.iter())
            .map(|(name, workspace)| {
                let kept = json!({
                    "team": workspace.team,
                    "pasted": workspace.pasted,
                    "disputed": workspace.disputed,
                    "asked": workspace.asked,
                });
                (name.clone(), kept)
            })
            .collect();
        let channels: Vec<Value> = (self.channels.iter())
            .map(|(channel, of)| match of {
                Of::Workspace(name) => json!({ "channel": channel, "workspace": name }),
                Of::Team(team) => json!({ "channel": channel, "team": team }),
            })
            .collect();
        json!({ "workspaces": workspaces, "channels": channels })
    }

    /// What [`Self::to_value`] wrote. Anything in it that is not a name or an ID is left out.
    pub fn from_value(value: &Value) -> Self {
        let mut workspaces = Self::default();
        for (name, kept) in value["workspaces"].as_object().into_iter().flatten() {
            if !is_workspace_name(name) {
                continue;
            }
            let team = kept["team"].as_str().filter(|team| is_team(team));
            let workspace = Workspace {
                team: team.map(str::to_string),
                pasted: team.is_some() && kept["pasted"] == true,
                disputed: kept["disputed"] == true,
                asked: kept["asked"] == true,
            };
            workspaces.known.insert(name.clone(), workspace);
        }
        for kept in value["channels"].as_array().into_iter().flatten() {
            let Some(channel) = kept["channel"].as_str().filter(|id| is_channel(id)) else {
                continue;
            };
            let name = kept["workspace"]
                .as_str()
                .filter(|name| is_workspace_name(name));
            let team = kept["team"].as_str().filter(|team| is_team(team));
            let of = match (name, team) {
                (Some(name), None) => Of::Workspace(name.to_string()),
                (None, Some(team)) => Of::Team(team.to_string()),
                _ => continue,
            };
            workspaces.channels.push((channel.to_string(), of));
        }
        workspaces.channels.truncate(MAX_OPENED);
        workspaces
    }
}

fn without_https(text: &str) -> Option<&str> {
    let scheme = text.get(..8)?;
    scheme
        .eq_ignore_ascii_case("https://")
        .then(|| &text[scheme.len()..])
}

/// An ID of Slack: one of `kinds`, then capital letters and digits.
fn is_id(text: &str, kinds: &[u8]) -> bool {
    (7..=24).contains(&text.len())
        && kinds.contains(&text.as_bytes()[0])
        && text
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
}

fn is_team(text: &str) -> bool {
    is_id(text, b"TE")
}

fn is_channel(text: &str) -> bool {
    is_id(text, b"CDG")
}

fn is_digits(text: &str, count: usize) -> bool {
    text.len() == count && text.bytes().all(|byte| byte.is_ascii_digit())
}

/// `p1700000000123456` as `1700000000.123456`.
fn message_time(part: &str) -> Option<String> {
    let digits = part.strip_prefix('p').filter(|text| is_digits(text, 16))?;
    Some(format!("{}.{}", &digits[..10], &digits[10..]))
}

/// A thread's link names the thread and its channel again, and nothing else.
fn only_names_a_thread(query: &str) -> bool {
    query.split('&').all(|pair| match pair.split_once('=') {
        Some(("thread_ts", time)) => time
            .split_once('.')
            .is_some_and(|(seconds, micros)| is_digits(seconds, 10) && is_digits(micros, 6)),
        Some(("cid", channel)) => is_channel(channel),
        _ => false,
    })
}

fn is_workspace_name(name: &str) -> bool {
    (1..=63).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !NO_WORKSPACE.contains(&name)
}

/// The workspace of `<name>.slack.com`, in small letters.
fn workspace_of_host(host: &str) -> Option<&str> {
    host.strip_suffix(".slack.com")
        .filter(|name| is_workspace_name(name))
}

/// The workspace any page of it names, such as `https://acme.slack.com/`.
fn workspace_of_address(link: &str) -> Option<String> {
    let rest = without_https(link).filter(|_| link.len() <= MAX_LINK_BYTES)?;
    let host = rest.split(['/', '?', '#']).next()?.to_ascii_lowercase();
    workspace_of_host(&host).map(str::to_string)
}

/// The ID in `app.slack.com/client/<ID>/…`, as the browser's address bar shows it.
fn team_of_pasted_address(text: &str) -> Option<&str> {
    let text = text.trim();
    if text.len() > MAX_LINK_BYTES || !text.is_ascii() {
        return None;
    }
    let (host, rest) = without_https(text).unwrap_or(text).split_once('/')?;
    if !host.eq_ignore_ascii_case(APP_HOST) {
        return None;
    }
    let team = rest
        .strip_prefix("client/")?
        .split(['/', '?', '#'])
        .next()?;
    is_team(team).then_some(team)
}

fn ends_link(letter: char) -> bool {
    !letter.is_ascii_graphic()
        || matches!(
            letter,
            '"' | '\'' | '<' | '>' | '|' | '\\' | '`' | '{' | '}' | '^' | '[' | ']' | '(' | ')'
        )
}

/// `T0123ABCD` from `: "T0123ABCD", …`, what follows a JSON key.
fn quoted_value(after_key: &str) -> Option<&str> {
    let value = after_key.trim_start().strip_prefix(':')?;
    let (value, _) = value.trim_start().strip_prefix('"')?.split_once('"')?;
    Some(value)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESSAGE: &str = "https://acme.slack.com/archives/C0123ABCD/p1700000000123456";
    const CLIENT: &str = "https://app.slack.com/client/T0123ABCD/C0123ABCD";

    fn link(text: &str) -> SlackLink {
        SlackLink::parse(text).unwrap_or_else(|| panic!("{text} is a Slack link"))
    }

    fn address(workspaces: &SlackWorkspaces, text: &str) -> Option<String> {
        link(text).app_address(workspaces)
    }

    fn knowing(name: &str, team: &str) -> SlackWorkspaces {
        let mut workspaces = SlackWorkspaces::default();
        workspaces.learn(name, team);
        workspaces
    }

    #[test]
    fn a_message_a_thread_and_a_channel_open_in_the_app() {
        let known = knowing("acme", "T0123ABCD");
        let message = "slack://channel?team=T0123ABCD&id=C0123ABCD&message=1700000000.123456";
        let channel = "slack://channel?team=T0123ABCD&id=C0123ABCD";
        let thread = format!("{MESSAGE}?thread_ts=1700000000.000001&cid=C0123ABCD");
        assert_eq!(address(&known, MESSAGE).as_deref(), Some(message));
        assert_eq!(address(&known, &thread).as_deref(), Some(message));
        for text in [
            "https://acme.slack.com/archives/C0123ABCD",
            "https://acme.slack.com/archives/C0123ABCD/",
            "HTTPS://Acme.Slack.com/archives/C0123ABCD",
            CLIENT,
        ] {
            assert_eq!(address(&known, text).as_deref(), Some(channel), "{text}");
        }
        assert_eq!(address(&SlackWorkspaces::default(), MESSAGE), None);
    }

    #[test]
    fn nothing_else_is_a_slack_link() {
        for text in [
            "",
            "https://",
            "http://acme.slack.com/archives/C0123ABCD",
            "slack://channel?team=T0123ABCD&id=C0123ABCD",
            "file:///archives/C0123ABCD",
            "https://slack.com/archives/C0123ABCD",
            "https://acme.slack.com",
            "https://acme.slack.com/",
            // Lookalike hosts.
            "https://acme.slack.com.evil.com/archives/C0123ABCD",
            "https://acmeslack.com/archives/C0123ABCD",
            "https://evil.com/acme.slack.com/archives/C0123ABCD",
            "https://acme.slack.com./archives/C0123ABCD",
            "https://.slack.com/archives/C0123ABCD",
            "https://-acme.slack.com/archives/C0123ABCD",
            "https://a.b.slack.com/archives/C0123ABCD",
            "https://acme_x.slack.com/archives/C0123ABCD",
            "https://acme.sl\u{0430}ck.com/archives/C0123ABCD",
            "https://acme.slack.co/archives/C0123ABCD",
            "https://files.slack.com/archives/C0123ABCD",
            // A port, a user or a password.
            "https://acme.slack.com:443/archives/C0123ABCD",
            "https://acme.slack.com@evil.com/archives/C0123ABCD",
            "https://me:pw@acme.slack.com/archives/C0123ABCD",
            "https://evil.com\\@acme.slack.com/archives/C0123ABCD",
            // Other pages, and anything added to a link.
            "https://acme.slack.com/files/U0123ABCD/F0123ABCD/a.png",
            "https://acme.slack.com/archives",
            "https://acme.slack.com/archives/U0123ABCD",
            "https://acme.slack.com/archives/c0123abcd",
            "https://acme.slack.com/archives/C0123ABCD&x=1",
            "https://acme.slack.com/archives/C0123ABCD%26x",
            "https://acme.slack.com/archives/C0123ABCD#x",
            "https://acme.slack.com/archives/C0123ABCD/..",
            "https://acme.slack.com//archives/C0123ABCD",
            "https://acme.slack.com/archives/C0123ABCD/p17",
            "https://acme.slack.com/archives/C0123ABCD/p170000000012345x",
            "https://acme.slack.com/archives/C0123ABCD/p1700000000123456/x",
            "https://acme.slack.com/archives/C0123ABCD?",
            "https://acme.slack.com/archives/C0123ABCD?redirect=https://evil.com",
            "https://acme.slack.com/archives/C0123ABCD?thread_ts=1&cid=C0123ABCD",
            "https://acme.slack.com/archives/C0123 ABCD",
            "https://acme.slack.com/archives/C0123ABCD\n--flag",
            "https://app.slack.com/client/T0123ABCD",
            "https://app.slack.com/client/U0123ABCD/C0123ABCD",
            "https://app.slack.com/client/T0123ABCD/C0123ABCD?x=1",
            "https://app.slack.com/client/T0123ABCD/C0123ABCD/thread",
            "https://app.slack.com/archives/C0123ABCD",
        ] {
            assert_eq!(SlackLink::parse(text), None, "{text}");
        }
        let long = format!("https://acme.slack.com/archives/C{}", "0".repeat(5000));
        assert_eq!(SlackLink::parse(&long), None);
    }

    #[test]
    fn two_links_to_one_channel_teach_the_id() {
        for order in [[MESSAGE, CLIENT], [CLIENT, MESSAGE]] {
            let mut workspaces = SlackWorkspaces::default();
            order.iter().for_each(|text| workspaces.see(&link(text)));
            assert!(address(&workspaces, MESSAGE).is_some(), "{order:?}");
        }
        // A channel two workspaces share says nothing.
        let mut workspaces = SlackWorkspaces::default();
        workspaces.see(&link("https://other.slack.com/archives/C0123ABCD"));
        workspaces.see(&link(MESSAGE));
        workspaces.see(&link(CLIENT));
        assert_eq!(address(&workspaces, MESSAGE), None);
    }

    #[test]
    fn a_text_teaches_the_id_beside_the_address() {
        let answer =
            r#"{"ok":true,"url":"https:\/\/acme.slack.com\/","team":"Acme","team_id":"T0123ABCD"}"#;
        let quoted = serde_json::to_string(&json!({ "text": answer })).unwrap();
        let links = format!("See <{MESSAGE}|this>, or {CLIENT}.");
        for text in [answer.to_string(), quoted, links] {
            let mut workspaces = SlackWorkspaces::default();
            workspaces.learn_from_value(&json!([{ "blocks": [text] }]));
            assert!(address(&workspaces, MESSAGE).is_some(), "{text}");
        }
        for text in [
            r#"{"url":"https://acme.slack.com/","team_id":"slack://x"}"#,
            r#"{"url":"https://acme.slack.com.evil.com/","team_id":"T0123ABCD"}"#,
            r#"{"a":"https://acme.slack.com/","b":"https://other.slack.com/","team_id":"T0123ABCD"}"#,
            r#""https://acme.slack.com/" é "team_id": "#,
        ] {
            let mut workspaces = SlackWorkspaces::default();
            workspaces.learn_from_text(text);
            assert_eq!(address(&workspaces, MESSAGE), None, "{text}");
        }
    }

    #[test]
    fn what_was_pasted_wins_and_two_ids_ask() {
        let mut workspaces = knowing("acme", "T0123ABCD");
        assert!(!workspaces.take_question("acme"));
        workspaces.learn("acme", "T9999ZZZZ");
        assert_eq!(address(&workspaces, MESSAGE), None);
        assert!(workspaces.take_question("acme"));
        assert!(!workspaces.take_question("acme"));
        workspaces.ask_again("acme");
        assert!(workspaces.take_question("acme"));
        assert!(workspaces.paste("acme", " app.slack.com/client/E0123ABCD/unreads \n"));
        workspaces.learn("acme", "T9999ZZZZ");
        let opened = address(&workspaces, MESSAGE).unwrap();
        assert!(opened.starts_with("slack://channel?team=E0123ABCD&id="));
    }

    #[test]
    fn only_slacks_own_address_can_be_pasted() {
        let mut workspaces = SlackWorkspaces::default();
        for text in [
            "",
            "T0123ABCD",
            MESSAGE,
            "https://app.slack.com/client/",
            "https://app.slack.com/client/T0123ABCD&x=1",
            "https://app.slack.com.evil.com/client/T0123ABCD/C0123ABCD",
            "http://app.slack.com/client/T0123ABCD/C0123ABCD",
        ] {
            assert!(!workspaces.paste("acme", text), "{text}");
        }
        assert!(!workspaces.paste("../acme", CLIENT));
        assert!(workspaces.paste("acme", CLIENT));
    }

    #[test]
    fn what_was_kept_comes_back_without_anything_else() {
        let mut workspaces = knowing("acme", "T0123ABCD");
        workspaces.see(&link(CLIENT));
        workspaces.see(&link("https://other.slack.com/archives/C7777AAAA"));
        workspaces.take_question("other");
        assert_eq!(
            SlackWorkspaces::from_value(&workspaces.to_value()),
            workspaces
        );
        let broken = json!({
            "workspaces": { "acme": { "team": "T1&id=x" }, "a b": { "team": "T0123ABCD" } },
            "channels": [{ "channel": "x" }, 7],
        });
        let read = SlackWorkspaces::from_value(&broken);
        assert_eq!(address(&read, MESSAGE), None);
        assert_eq!(
            SlackWorkspaces::from_value(&Value::Null),
            Default::default()
        );
    }
}
