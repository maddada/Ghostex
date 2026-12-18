//! `#123` that names an issue in some other repository: `owner/repo#123`, `owner/repo #123`, or a
//! `#123` next to an address of that issue.
//!
//! CDXC:SessionChat 2026-12-18 DECISION:
//! User, after "xorg/xserver #1775" on an Inbox card opened maddada/Ghostex #1775: "let's please
//! edit ghostex so #1775 link is the right link to that different repo not to ghostex repo". A
//! `#123` links to the project's own repository only when no other repository is named with it.
//! `owner/repo#123` (GitHub's own shorthand) links to that GitHub repository unless the same
//! text has an address in that repository elsewhere (GitLab's `xorg/xserver`); `owner/repo #123`
//! links only when the same text has an address in that repository (a GitLab one too), and stays
//! plain text otherwise, since the name alone does not say where it lives; a bare `#123` next to
//! an issue, pull request, merge request or work item address with that number links to that
//! address. Text already inside a link keeps its link (`issue_links.rs` never looks into links).
//! SEE-ALSO: transcript/issue_links.rs (the walk that uses this), questions/form_links.rs (cards).

/// A `#123` that links somewhere other than the project's own issues.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherIssue {
    /// Where the link's words start: the repository name's first byte, or the `#`.
    pub start: usize,
    /// The end of the number.
    pub end: usize,
    /// Where it opens; `None` when another repository is named but its address is unknown, so the
    /// words stay plain text.
    pub url: Option<String>,
}

fn owner_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

fn name_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.')
}

/// The end of a `#123`'s digits when the `#` at `hash` starts one: 1 to 9 digits, no leading zero,
/// not six or eight (a hex colour), with no word character, `/` or `-` after them.
pub(crate) fn number_end(bytes: &[u8], hash: usize) -> Option<usize> {
    if bytes.get(hash) != Some(&b'#') {
        return None;
    }
    let end = hash
        + 1
        + bytes[hash + 1..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count();
    let digits = end - hash - 1;
    let closes = end >= bytes.len()
        || !(bytes[end].is_ascii_alphanumeric() || matches!(bytes[end], b'_' | b'/' | b'-'));
    (closes && (1..=9).contains(&digits) && digits != 6 && digits != 8 && bytes[hash + 1] != b'0')
        .then_some(end)
}

/// The repository named right before the `#` at `hash` (`owner/repo#`, or `owner/repo #` with
/// spaces between): its start, its path segments and whether a space separates it from the `#`.
pub(crate) fn repository_before(text: &str, hash: usize) -> Option<(usize, Vec<&str>, bool)> {
    let bytes = text.as_bytes();
    // Spaces and emphasis marks may sit between the name and its `#` (`owner/repo **#12**`).
    let mut end = hash;
    while end > 0 && matches!(bytes[end - 1], b' ' | b'*' | b'~') {
        end -= 1;
    }
    let spaced = end < hash;
    let mut start = end;
    while start > 0 && (name_byte(bytes[start - 1]) || bytes[start - 1] == b'/') {
        start -= 1;
    }
    // Part of an address or a longer token (`a:b/c`, `x@y/z`, `~/a/b`): not a repository name.
    if start > 0
        && !bytes[start - 1].is_ascii_whitespace()
        && !b"([{\"'`*_,;".contains(&bytes[start - 1])
    {
        return None;
    }
    let segments: Vec<&str> = text[start..end].split('/').collect();
    let owner = *segments.first()?;
    let named = segments.len() >= 2
        && segments
            .iter()
            .all(|segment| !segment.is_empty() && segment.bytes().all(name_byte))
        && owner.bytes().all(owner_byte)
        && owner.bytes().any(|byte| byte.is_ascii_alphabetic());
    named.then_some((start, segments, spaced))
}

/// One web address in the text, split for matching.
struct Address<'a> {
    scheme: &'a str,
    authority: &'a str,
    segments: Vec<&'a str>,
}

impl Address<'_> {
    fn host(&self) -> String {
        let host = self.authority.rsplit('@').next().unwrap_or_default();
        host.split(':')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase()
    }

    fn github(&self) -> bool {
        matches!(self.host().as_str(), "github.com" | "www.github.com")
    }

    fn url(&self, segments: &[&str]) -> String {
        format!(
            "{}://{}/{}",
            self.scheme,
            self.authority,
            segments.join("/")
        )
    }

    /// The address up to `<kind>/<number>` when it points at issue or pull request `number`.
    fn item(&self, number: &str) -> Option<String> {
        let at = (1..self.segments.len()).find(|&at| {
            self.segments[at] == number
                && matches!(
                    self.segments[at - 1].to_ascii_lowercase().as_str(),
                    "issues" | "issue" | "pull" | "pulls" | "merge_requests" | "work_items"
                )
        })?;
        Some(self.url(&self.segments[..=at]))
    }

    /// Whether the address's path starts with the repository's segments.
    fn in_repository(&self, repository: &[&str]) -> bool {
        self.segments.len() >= repository.len()
            && repository
                .iter()
                .zip(&self.segments)
                .all(|(name, segment)| name.eq_ignore_ascii_case(segment))
    }
}

/// Every `http(s)://` address in `text` whose host and path use only characters that are safe in
/// a Markdown link's destination.
fn addresses(text: &str) -> Vec<Address<'_>> {
    let lower = text.to_ascii_lowercase();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = lower[at..].find("http") {
        let start = at + offset;
        at = start + 4;
        let rest = &text[start..];
        let Some((scheme, after)) = rest.split_once("://") else {
            continue;
        };
        if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
            continue;
        }
        let token = after
            .split(|c: char| c.is_whitespace() || "()[]<>\"'`|".contains(c))
            .next()
            .unwrap_or_default();
        let token = token.split(['?', '#']).next().unwrap_or_default();
        let token = token.trim_end_matches(['.', ',', ';', ':', '!']);
        let (authority, path) = token.split_once('/').unwrap_or((token, ""));
        let safe = |byte: u8| byte.is_ascii_alphanumeric() || b"-._~%+@:".contains(&byte);
        if authority.is_empty()
            || !authority.bytes().all(safe)
            || !path.bytes().all(|b| safe(b) || b == b'/')
        {
            continue;
        }
        found.push(Address {
            scheme,
            authority,
            segments: path
                .split('/')
                .filter(|segment| !segment.is_empty())
                .collect(),
        });
    }
    found
}

/// The other repository's `#123` at `hash` in `text`, reading `context` (the whole message or
/// card text `text` is part of) for addresses. `None` when the `#` is not a `#123`, or names the
/// project's own issue.
pub fn other_issue_at(text: &str, hash: usize, context: &str) -> Option<OtherIssue> {
    let end = number_end(text.as_bytes(), hash)?;
    let number = &text[hash + 1..end];
    if let Some((start, repository, spaced)) = repository_before(text, hash) {
        let found = addresses(context);
        let mut url = found
            .iter()
            .filter(|address| address.in_repository(&repository))
            .find_map(|address| address.item(number));
        if url.is_none() {
            url = found
                .iter()
                .find(|address| address.in_repository(&repository))
                .map(|address| {
                    let mut path = address.segments[..repository.len()].to_vec();
                    let gitlab = address.segments.get(repository.len()) == Some(&"-")
                        || address.host().contains("gitlab");
                    if gitlab && !address.github() {
                        path.push("-");
                    }
                    path.extend(["issues", number]);
                    address.url(&path)
                });
        }
        if url.is_none() && !spaced && repository.len() == 2 {
            url = Some(format!(
                "https://github.com/{}/{}/issues/{number}",
                repository[0], repository[1]
            ));
        }
        return Some(OtherIssue { start, end, url });
    }
    let bytes = text.as_bytes();
    if hash > 0
        && (bytes[hash - 1].is_ascii_alphanumeric()
            || matches!(bytes[hash - 1], b'_' | b'/' | b'#' | b'&'))
    {
        return None;
    }
    let url = addresses(context)
        .iter()
        .find_map(|address| address.item(number))?;
    Some(OtherIssue {
        start: hash,
        end,
        url: Some(url),
    })
}

/// Whether `text` has a `#123` naming another repository's issue.
pub(crate) fn has_other_issue_evidence(text: &str) -> bool {
    let mut at = 0;
    while let Some(offset) = text[at..].find('#') {
        let hash = at + offset;
        if other_issue_at(text, hash, text).is_some() {
            return true;
        }
        at = hash + 1;
    }
    false
}
