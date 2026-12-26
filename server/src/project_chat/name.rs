//! What an "Ask an agent" chat is called before its agent or the user names it.

use crate::agents::{clean_link, clip, looks_secret, without_secrets};

/// CDXC:AddProject 2026-12-26 DECISION:
/// User, of such a chat that was called "Claude Session": "please change this default name for it". It is called "New project" from the start, and "Add project: <name>" once the project is known: from a repository address or folder in the user's words, else from the project the agent opens (no_project/after_turn.rs). A name the agent, the background model or the user gives it replaces this one.
pub(super) fn name_for(text: &str) -> String {
    match project_in(text) {
        Some(project) => named_after(&project),
        None => "New project".to_string(),
    }
}

pub(crate) fn named_after(project: &str) -> String {
    let project = without_secrets(project);
    let project: Vec<&str> = project.split_whitespace().collect();
    let project: String = project.join(" ").chars().take(MAX_CHARS).collect();
    match project.is_empty() || looks_secret(&project) {
        true => "New project".to_string(),
        false => format!("Add project: {project}"),
    }
}

/// The longest project name shown.
const MAX_CHARS: usize = 48;

/// Sites whose addresses are `<owner>/<repository>/…`.
const OWNER_AND_REPOSITORY: [&str; 3] = ["github.com", "bitbucket.org", "codeberg.org"];

/// The project that the first address or folder in `text` names.
fn project_in(text: &str) -> Option<String> {
    // Cleaned first: a sign-in may hold a character the words are split at.
    let text = without_secrets(clip(text));
    // Between two quotes of any kind. An apostrophe elsewhere pairs with nothing that is a folder.
    let mut parts: Vec<&str> = text.split(['"', '`', '\'']).skip(1).collect();
    parts.pop();
    let mut quoted = parts.into_iter().filter(|part| !part.contains('\n'));
    let quoted = quoted.find_map(folder);
    let mut words = text
        .split(|c: char| {
            c.is_whitespace() || matches!(c, '<' | '>' | '(' | ')' | '[' | ']' | '"' | '`')
        })
        .map(|word| word.trim_matches(['\'', ',', ';', '!', '*']))
        .map(|word| word.trim_end_matches(['.', ':', '?']));
    words
        .clone()
        .find_map(address)
        .or(quoted)
        .or_else(|| words.find_map(folder))
}

fn address(word: &str) -> Option<String> {
    if let Some((_, link)) = word.split_once("://") {
        let link = clean_link(link);
        let (host, path) = link.split_once('/')?;
        return repository(host, path);
    }
    // `git@github.com:owner/repository.git`
    if let Some((before, path)) = word.split_once(':') {
        let host = before.strip_prefix("git@").unwrap_or(before);
        if before.starts_with("git@") && host.contains('.') {
            return repository(host, path);
        }
    }
    // `github.com/owner/repository`
    let (host, path) = word.split_once('/')?;
    let known = OWNER_AND_REPOSITORY.contains(&host.trim_start_matches("www."));
    (known || host == "gitlab.com")
        .then(|| clean_link(path))
        .and_then(|path| repository(host, &path))
}

fn repository(host: &str, path: &str) -> Option<String> {
    let host = host.split(':').next().unwrap_or(host);
    let host = host.trim_start_matches("www.");
    // GitLab's own pages of a repository come after `/-/`.
    let path = path.split("/-/").next().unwrap_or(path);
    let mut parts = path.split('/').filter(|part| !part.is_empty());
    let part = match OWNER_AND_REPOSITORY.contains(&host) {
        true => parts.nth(1),
        // A repository needs an owner here too; `https://example.com/pricing` is a page.
        false => parts.clone().nth(1).and(parts.next_back()),
    }?;
    plain(part.strip_suffix(".git").unwrap_or(part))
}

/// The last part of a folder's path: `~/dev/bakery`, `/srv/bakery/`, `C:\code\bakery`.
fn folder(word: &str) -> Option<String> {
    let word = word.trim();
    let windows = word.as_bytes().get(1..3) == Some(b":\\");
    if !(windows || word.starts_with('/') || word.starts_with("~/") || word.starts_with("./")) {
        return None;
    }
    let mut parts = word.split(['/', '\\']).filter(|part| !part.is_empty());
    let last = parts.next_back()?;
    // A lone `/word` is a command, not a folder.
    parts.next()?;
    plain(last)
}

fn plain(name: &str) -> Option<String> {
    let name = name.trim();
    let is_plain = name.chars().any(char::is_alphanumeric)
        && !name.contains(['@', '=', '&', '%', '\u{2026}'])
        && !name.chars().any(char::is_control)
        && !looks_secret(name);
    is_plain.then(|| name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_is_called_by_the_project_the_words_name_and_by_no_secret() {
        let key = "ghp_abcdEFGH1234ijklMNOP5678qrstUVWX";
        for (text, name) in [
            (
                "https://github.com/crumbs/bakery-website\nnext to the shop folder pls".to_string(),
                "Add project: bakery-website",
            ),
            (
                format!("clone https://me:{key}@github.com/crumbs/bakery-website.git"),
                "Add project: bakery-website",
            ),
            (
                "https://github.com/crumbs/bakery-website/tree/main/src?tab=readme#top".into(),
                "Add project: bakery-website",
            ),
            (
                "get git@github.com:crumbs/bakery-website.git, please".into(),
                "Add project: bakery-website",
            ),
            (
                "https://gitlab.com/crumbs/web/bakery-website/-/tree/main".into(),
                "Add project: bakery-website",
            ),
            (
                "github.com/crumbs/bakery-website".into(),
                "Add project: bakery-website",
            ),
            (
                "open ~/dev/bakery-website/".into(),
                "Add project: bakery-website",
            ),
            (
                "open \"/home/me/my work/bakery website\"".into(),
                "Add project: bakery website",
            ),
            (
                r"C:\code\bakery-website".into(),
                "Add project: bakery-website",
            ),
            (format!("https://github.com/crumbs/{key}"), "New project"),
            (format!("https://example.com/{key}"), "New project"),
            ("https://example.com/pricing".into(), "New project"),
            (
                "don't ask, open '/home/me/my work/bakery website'".into(),
                "Add project: bakery website",
            ),
            (
                "https://me:or/ch/id(99@github.com/crumbs/bakery-website".into(),
                "Add project: bakery-website",
            ),
            ("the bakery website from my laptop".into(), "New project"),
        ] {
            assert_eq!(name_for(&text), name, "{text}");
        }
        assert_eq!(
            named_after("https://me:orchid99@example.com/r"),
            "Add project: https://example.com/r"
        );
        assert_eq!(
            named_after("Bakery\nWebsite"),
            "Add project: Bakery Website"
        );
    }
}
