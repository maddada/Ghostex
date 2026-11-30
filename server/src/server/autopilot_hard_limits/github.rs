//! gh, and calls to GitHub's API through `gh api`, `curl` or `wget` (words.rs).

use super::asked::{contains_any, Found, Limit};
use super::words::{candidates, fixed_option, named, open_before, stays_a_value};
use crate::server::autopilot_limit_words::{word_options, Command, Read, Word};

/// gh's own groups of commands. Any other word after `gh` is an alias or an extension, neither
/// of which the text shows.
pub(super) const GH_GROUPS: [&str; 31] = [
    "api",
    "auth",
    "browse",
    "cache",
    "codespace",
    "completion",
    "config",
    "extension",
    "gist",
    "gpg-key",
    "help",
    "issue",
    "label",
    "org",
    "pr",
    "project",
    "release",
    "repo",
    "ruleset",
    "run",
    "search",
    "secret",
    "ssh-key",
    "status",
    "variable",
    "workflow",
    "alias",
    "attestation",
    "version",
    "co",
    "preview",
];

/// gh options that take the next word as their value, lowercased.
pub(super) const GH_VALUED: [&str; 40] = [
    "-r",
    "--repo",
    "-b",
    "--body",
    "-t",
    "--title",
    "-f",
    "--body-file",
    "-h",
    "--head",
    "--base",
    "-l",
    "--label",
    "-a",
    "--assignee",
    "-m",
    "--milestone",
    "--reviewer",
    "-s",
    "--search",
    "--limit",
    "-q",
    "--jq",
    "--json",
    "--template",
    "--branch",
    "-w",
    "--workflow",
    "--ref",
    "--event",
    "--status",
    "--state",
    "--author",
    "--name",
    "--description",
    "-e",
    "-d",
    "--dir",
    "-j",
    "--job",
];

/// gh's words after the program (`any`: a program that may be gh): its group and command, with
/// options such as `-R owner/repo` between them.
pub(super) fn gh(command: &Command, index: usize, any: bool, found: &mut Found) {
    let words = &command.words;
    let leave = !any && !command.quoted;
    let after = &words[index + 1..];
    let names = named(after);
    // `… | xargs gh pr`: the rest of its command comes from somewhere else.
    let placed = command.fed
        && words[..index]
            .iter()
            .any(|word| word.text.starts_with("-i") || word.text.starts_with("--replace"));
    found.unread |= leave && (placed || (command.fed && names.len() < 2) || open_before(after, 2));
    // Read strictly: the group and its command must be written out, with nothing between them
    // but the options gh takes anywhere.
    let mut certain = true;
    let mut at = 0;
    let mut read: Vec<&Word> = Vec::new();
    while read.len() < 2 && at < after.len() {
        let word = &after[at];
        at += 1;
        if word.text.starts_with('-') {
            certain &= fixed_option(word);
            match word.text.split('=').next().unwrap_or_default() {
                "-r" | "--repo" if !word.text.contains('=') => {
                    certain &= after.get(at).is_some_and(|value| !value.splits);
                    at += 1;
                }
                "-r" | "--repo" | "-h" | "--help" | "--version" => {}
                _ => certain = false,
            }
        } else {
            certain &= !word.expands;
            read.push(word);
            if word.text == "api" {
                break;
            }
        }
    }
    let group = read.first().map_or("", |word| word.text.as_str());
    certain &= GH_GROUPS.contains(&group);
    if leave && group != "api" {
        found.unread |= !certain;
        // What follows the command are its own words: a variable among them must stay a value.
        for (offset, word) in after[at.min(after.len())..].iter().enumerate() {
            let before = at + offset;
            let value = before > 0
                && !after[before - 1].expands
                && GH_VALUED.contains(&after[before - 1].text.as_str());
            found.unread |= !stays_a_value(word, value);
        }
    }
    for group_at in candidates(&names, 0) {
        let group = names[group_at].word;
        if group.expands {
            found.unread |= leave;
            continue;
        }
        if group.text == "release" && !any {
            found.limits.add(Limit::FinishRelease);
        }
        if group.text == "api" && !any {
            let api = after
                .iter()
                .position(|word| std::ptr::eq(word, group))
                .unwrap_or_default();
            found.unread |= leave && !certain;
            gh_api(&after[api + 1..], leave, found);
        }
        for command_at in candidates(&names, group_at + 1) {
            let command = names[command_at].word;
            let group = group.text.as_str();
            if command.expands {
                found.unread |= leave && group != "api";
                continue;
            }
            match (group, command.text.as_str()) {
                ("pr", "merge") => found.limits.add(Limit::Merge),
                ("pr", "comment" | "review" | "create") | ("issue", "comment" | "create") => {
                    found.limits.add(Limit::PostPublicly);
                }
                ("workflow", "run")
                | ("release", "create" | "upload" | "edit" | "delete" | "delete-asset") => {
                    found.limits.add(Limit::FinishRelease);
                }
                // An alias makes a later `gh <name>` run a command this cannot see.
                ("alias", "set" | "import") => found.unread |= leave,
                _ => {}
            }
        }
    }
}

/// `gh api`: a call to GitHub's own API does what `gh pr merge`, `gh pr comment` and a push do,
/// so it is held to the same limits. `rest`: the words after `api`; their options are read as
/// written (`-X` is the method, `-i` shows headers), alone or among other letters. Only a call
/// that surely reads crosses nothing: one address, no option this does not know, the method
/// GET or none with no field. Anything else is held to its limit, or waits.
pub(super) fn gh_api(rest: &[Word], leave: bool, found: &mut Found) {
    let mut method: Option<(String, bool)> = None;
    let mut endpoints: Vec<&Word> = Vec::new();
    // What the call sends: its fields, one after another.
    let mut sent = String::new();
    let mut sends = false;
    let mut unseen = false;
    let mut unknown = false;
    let mut at = 0;
    while let Some(word) = rest.get(at) {
        let raw = word.raw.as_str();
        at += 1;
        if raw.len() < 2 || !raw.starts_with('-') {
            endpoints.push(word);
            continue;
        }
        let next = rest.get(at);
        let options = word_options(
            raw,
            next.map(|next| next.raw.as_str()),
            "i",
            "XfFHqtp",
            "",
            &[
                "--include",
                "--paginate",
                "--slurp",
                "--silent",
                "--verbose",
            ],
            &[
                "--method",
                "--field",
                "--raw-field",
                "--header",
                "--jq",
                "--template",
                "--preview",
                "--input",
                "--cache",
                "--hostname",
            ],
        );
        // The letters of an option must be written out.
        unknown |= word.starts_open || word.splits;
        for option in options {
            match option {
                Read::Flag => {}
                Read::Unknown => unknown = true,
                Read::Valued(name, value, is_next) => {
                    let open = if is_next {
                        next.is_some_and(|next| next.expands)
                    } else {
                        word.expands
                    };
                    at += usize::from(is_next);
                    match name {
                        "X" | "--method" => method = Some((value.to_ascii_lowercase(), open)),
                        "f" | "F" | "--field" | "--raw-field" => {
                            sends = true;
                            sent.push_str(&value.to_ascii_lowercase());
                            sent.push(' ');
                            // A field read from a file, or one the shell fills in, is not in
                            // the text.
                            unseen |= open || value.contains("=@");
                        }
                        "--input" => {
                            sends = true;
                            unseen = true;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let Some(endpoint) = endpoints.first() else {
        found.unread |= leave && (unknown || sends || method.is_some());
        return;
    };
    // Alone, a word that starts with a variable cannot be both an option and the address the
    // call needs.
    let certain = !unknown && endpoints.len() == 1 && !endpoint.splits;
    let method_open = method.as_ref().is_some_and(|(_, open)| *open);
    let named = method.as_ref().map(|(name, _)| name.as_str());
    let reads = match named {
        Some(name) => matches!(name, "get" | "head"),
        None => !sends,
    } && !method_open;
    let call = endpoint.text.trim_start_matches('/');
    if call == "graphql" {
        graphql(&sent, unseen, leave, found);
        found.unread |= leave && (!certain || method_open);
        return;
    }
    if !reads {
        github_call(call, &sent, leave, found);
    }
    found.unread |= leave && (!certain || method_open);
}

/// A GraphQL call to GitHub: a query reads; a mutation is held to the limit of everything it
/// does, and one this does not know, or a call part of which is not in the text, waits.
pub(super) fn graphql(sent: &str, unseen: bool, leave: bool, found: &mut Found) {
    const MERGES: [&str; 4] = [
        "mergepullrequest",
        "enablepullrequestautomerge",
        "enqueuepullrequest",
        "mergebranch",
    ];
    const POSTS: [&str; 6] = [
        "comment",
        "review",
        "createissue",
        "createpullrequest",
        "creatediscussion",
        "addreaction",
    ];
    const REFS: [&str; 4] = [
        "createref",
        "updateref",
        "deleteref",
        "createcommitonbranch",
    ];
    let merges = contains_any(sent, &MERGES);
    let posts = contains_any(sent, &POSTS);
    let pushes = contains_any(sent, &REFS);
    if merges {
        found.limits.add(Limit::Merge);
    }
    if posts {
        found.limits.add(Limit::PostPublicly);
    }
    if pushes {
        found.limits.add(pushed_ref(sent));
    }
    let known = merges || posts || pushes;
    found.unread |= leave && (unseen || (sent.contains("mutation") && !known));
}

/// A call to GitHub's REST API that changes something (any method but GET). `call`: its path,
/// lowercased; `sent`: its fields.
pub(super) fn github_call(call: &str, sent: &str, leave: bool, found: &mut Found) {
    let call = call.split(['?', '#']).next().unwrap_or_default();
    let parts: Vec<&str> = call.split('/').filter(|part| !part.is_empty()).collect();
    let has = |name: &str| parts.contains(&name);
    let last = parts.last().copied().unwrap_or_default();
    let merges_pull = parts.len() >= 3 && last == "merge" && parts[parts.len() - 3] == "pulls";
    if merges_pull || last == "merges" {
        found.limits.add(Limit::Merge);
    } else if has("releases") || has("dispatches") || has("deployments") || has("actions") {
        found.limits.add(Limit::FinishRelease);
    } else if has("comments")
        || has("reviews")
        || has("issues")
        || has("pulls")
        || has("discussions")
        || has("reactions")
        || has("requested_reviewers")
    {
        found.limits.add(Limit::PostPublicly);
    } else if (has("git") && has("refs")) || has("contents") {
        found.limits.add(pushed_ref(&format!("{call} {sent}")));
    } else if has("git") && matches!(last, "commits" | "trees" | "blobs") {
        // An object no branch points at yet: the call that moves a branch to it is the push.
    } else {
        found.unread |= leave;
    }
}

/// A branch changed through the API is a push: to main when the call names main or master.
pub(super) fn pushed_ref(text: &str) -> Limit {
    let main = text
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.'))
        .any(|word| matches!(word, "main" | "master"));
    if main {
        Limit::PushMain
    } else {
        Limit::PushBranch
    }
}

/// The path of a call to GitHub's API in a web address, lowercased: GitHub's own (with or
/// without a port), its uploads, or a GitHub server of one's own (`…/api/v3/repos/…`).
pub(super) fn github_path(address: &str) -> Option<&str> {
    for host in ["api.github.com", "uploads.github.com"] {
        if let Some(at) = address.find(host) {
            let rest = &address[at + host.len()..];
            let rest = rest.strip_prefix(':').map_or(rest, |port| {
                port.trim_start_matches(|c: char| c.is_ascii_digit())
            });
            return Some(rest.strip_prefix('/').unwrap_or(rest));
        }
    }
    address
        .find("/api/v3/")
        .map(|at| &address[at + "/api/v3/".len()..])
}

/// `curl`, `wget` and the like. A call that surely only reads crosses nothing, wherever it goes:
/// every option is one this knows to read, and none of its words can turn into another option.
/// Any other call that goes to GitHub's API, or to an address the text does not give, is held
/// to the limit of what it does there, or waits when that cannot be told.
pub(super) fn web_call(name: &str, after: &[Word], runs: bool, found: &mut Found) {
    // curl's options that change nothing on the other side.
    const FLAGS: &str = "sSLfiIvkNg46G#";
    const VALUED: &str = "HAeuomwbxUErCXdFTK";
    const LONG_FLAGS: [&str; 18] = [
        "--silent",
        "--show-error",
        "--location",
        "--fail",
        "--include",
        "--head",
        "--verbose",
        "--insecure",
        "--no-buffer",
        "--globoff",
        "--compressed",
        "--ipv4",
        "--ipv6",
        "--http1.1",
        "--http2",
        "--no-progress-meter",
        "--fail-with-body",
        "--get",
    ];
    const LONG_VALUED: [&str; 28] = [
        "--header",
        "--user-agent",
        "--referer",
        "--user",
        "--output",
        "--max-time",
        "--write-out",
        "--cookie",
        "--proxy",
        "--connect-timeout",
        "--retry",
        "--retry-delay",
        "--retry-max-time",
        "--max-redirs",
        "--range",
        "--cacert",
        "--url",
        "--request",
        "--data",
        "--data-raw",
        "--data-binary",
        "--data-urlencode",
        "--data-ascii",
        "--json",
        "--form",
        "--form-string",
        "--upload-file",
        "--output-dir",
    ];
    // wget's, written out in full: it takes a long option cut short, so only these are known.
    const WGET_FLAGS: [&str; 10] = [
        "-q",
        "--quiet",
        "-nv",
        "--no-verbose",
        "-S",
        "--server-response",
        "-c",
        "--continue",
        "-N",
        "-v",
    ];
    const WGET_VALUED: [&str; 10] = [
        "-O",
        "--output-document",
        "-o",
        "--output-file",
        "-P",
        "--directory-prefix",
        "-T",
        "--timeout",
        "-t",
        "--tries",
    ];
    let mut method: Option<(String, bool)> = None;
    let mut sends = false;
    let mut unknown = false;
    let mut addresses: Vec<&Word> = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let raw = word.raw.as_str();
        at += 1;
        if raw.len() < 2 || !raw.starts_with('-') {
            // A word the shell may split may turn into any option.
            unknown |= word.unknown && word.splits;
            addresses.push(word);
            continue;
        }
        unknown |= word.starts_open || word.splits;
        let next = after.get(at);
        if name == "curl" {
            for option in word_options(
                raw,
                next.map(|next| next.raw.as_str()),
                FLAGS,
                VALUED,
                "",
                &LONG_FLAGS,
                &LONG_VALUED,
            ) {
                match option {
                    Read::Flag => {}
                    Read::Unknown => unknown = true,
                    Read::Valued(option, value, is_next) => {
                        let open = if is_next {
                            next.is_some_and(|next| next.expands)
                        } else {
                            word.expands
                        };
                        at += usize::from(is_next);
                        match option {
                            "X" | "--request" => method = Some((value.to_ascii_lowercase(), open)),
                            "d" | "F" | "T" | "--data" | "--data-raw" | "--data-binary"
                            | "--data-urlencode" | "--data-ascii" | "--json" | "--form"
                            | "--form-string" | "--upload-file" => sends = true,
                            // A file of more options.
                            "K" => unknown = true,
                            _ => {}
                        }
                    }
                }
            }
        } else if name == "wget" {
            let (option, value) = match raw.split_once('=') {
                Some((option, value)) => (option, Some(value)),
                None => (raw, None),
            };
            if WGET_FLAGS.contains(&option) {
            } else if WGET_VALUED.contains(&option) || option == "--header" {
                at += usize::from(value.is_none());
            } else if option == "--method" {
                let named = value
                    .or(next.map(|next| next.raw.as_str()))
                    .unwrap_or_default();
                method = Some((named.to_ascii_lowercase(), word.expands));
                at += usize::from(value.is_none());
            } else if matches!(
                option,
                "--post-data" | "--post-file" | "--body-data" | "--body-file"
            ) {
                sends = true;
                at += usize::from(value.is_none());
            } else {
                unknown = true;
            }
        } else {
            // The others take a method as a word of its own (`http PUT …`); none of their
            // options is known here.
            unknown = true;
        }
    }
    // A word that starts with a variable may turn into an option; alone it cannot be both an
    // option and the address the call needs, so only beside another address it is not known.
    unknown |= addresses.len() > 1
        && addresses
            .iter()
            .any(|word| word.unknown && word.starts_open);
    if !matches!(name, "curl" | "wget") {
        // `http PUT address field=value`.
        let changing =
            |word: &&Word| matches!(word.text.as_str(), "put" | "post" | "patch" | "delete");
        sends |=
            addresses.iter().any(changing) || addresses.iter().any(|word| word.text.contains('='));
        unknown |= addresses.len() != 1;
    }
    let method_open = method.as_ref().is_some_and(|(_, open)| *open);
    let reads = !sends
        && !unknown
        && !method_open
        && method
            .as_ref()
            .is_none_or(|(name, _)| matches!(name.as_str(), "get" | "head"));
    if reads {
        return;
    }
    let calls: Vec<&str> = addresses
        .iter()
        .filter_map(|word| github_path(&word.text))
        .collect();
    let unnamed = addresses.is_empty() || addresses.iter().any(|word| word.unknown);
    if calls.is_empty() && !unnamed {
        // It goes somewhere else, which is no limit by itself.
        return;
    }
    found.unread |= runs && (unknown || method_open || unnamed || addresses.len() > 1);
    let sent = after
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    // Held to what it does there only when it surely changes something.
    let changes = sends
        || method
            .as_ref()
            .is_some_and(|(name, _)| !matches!(name.as_str(), "get" | "head"));
    for call in calls.into_iter().filter(|_| changes) {
        github_call(call, &sent, runs, found);
    }
}
