//! gh, and calls to GitHub's API through `gh api`, `curl` or `wget` (words.rs).

use super::asked::{contains_any, Found, Limit};
use super::words::{candidates, fixed_option, named, open_before, stays_a_value};
use crate::server::autopilot_limit_words::{word_options, Command, Read, Unread, Word};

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
    found.wait(
        leave && (placed || (command.fed && names.len() < 2) || open_before(after, 2)),
        Unread::Gh,
    );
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
        found.wait(!certain, Unread::Gh);
        // What follows the command are its own words: a variable among them must stay a value.
        for (offset, word) in after[at.min(after.len())..].iter().enumerate() {
            let before = at + offset;
            let value = before > 0
                && !after[before - 1].expands
                && GH_VALUED.contains(&after[before - 1].text.as_str());
            found.wait(!stays_a_value(word, value), Unread::Gh);
        }
    }
    for group_at in candidates(&names, 0) {
        let group = names[group_at].word;
        if group.expands {
            found.wait(leave, Unread::Gh);
            continue;
        }
        // CDXC:Autopilot 2026-12-16 WHY: `gh release list` and `gh release view` only look, yet every `gh release` counted as finishing a release, so a read-only thread could not list releases (GitHub #1701). Only those two, written out, are no release; any other command word, one the shell fills in, or none at all still is.
        if group.text == "release" && !any {
            let looks = |at: usize| {
                names.get(at).is_some_and(|name| {
                    !name.word.expands && matches!(name.word.text.as_str(), "list" | "view")
                })
            };
            let commands: Vec<usize> = candidates(&names, group_at + 1).collect();
            if commands.is_empty() || !commands.iter().all(|at| looks(*at)) {
                found.limits.add(Limit::FinishRelease);
            }
        }
        if group.text == "api" && !any {
            let api = after
                .iter()
                .position(|word| std::ptr::eq(word, group))
                .unwrap_or_default();
            found.wait(leave && !certain, Unread::Gh);
            gh_api(&after[api + 1..], leave, found);
        }
        for command_at in candidates(&names, group_at + 1) {
            let command = names[command_at].word;
            let group = group.text.as_str();
            if command.expands {
                found.wait(leave && group != "api", Unread::Gh);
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
                ("alias", "set" | "import") => found.wait(leave, Unread::Gh),
                // gh's own settings: the editor, the pager and the browser it starts.
                ("config", "set" | "clear-cache") if !any => {
                    found.limits.add(Limit::WriteProtected);
                }
                // It writes git's own settings (the program git asks for a login).
                ("auth", "setup-git") if !any => found.limits.add(Limit::WriteProtected),
                // An extension is a program gh fetches and runs; a codespace runs what it is
                // handed somewhere else, and copies files here; a run's files are unpacked
                // where it runs under names the command does not show.
                ("extension" | "ext" | "extensions", _) | ("run", "download") => {
                    found.wait(
                        leave && !matches!(command.text.as_str(), "list" | "search" | "browse"),
                        Unread::Gh,
                    );
                }
                ("codespace" | "cs", sub) => {
                    found.wait(leave && !matches!(sub, "list" | "view"), Unread::Gh);
                }
                // What follows `--` is handed to git as its own options.
                ("repo", "clone" | "fork" | "sync") | ("gist", "clone") | ("pr", "checkout") => {
                    found.wait(
                        leave && after.iter().any(|word| word.text == "--"),
                        Unread::Gh,
                    );
                }
                _ => {}
            }
            // What the user's "GitHub commands" choice may hold (asked.rs `Limits::held_by`).
            if !any {
                let sub = names.get(command_at + 1).map(|name| name.word);
                if hard_to_undo(group, command.text.as_str(), sub) {
                    found.limits.add(Limit::GhRisky);
                } else if changes_things(group, command.text.as_str()) {
                    found.limits.add(Limit::GhChange);
                }
            }
        }
    }
}

/// Whether a `gh` command is hard to undo or touches access: it deletes something, creates,
/// renames, archives, transfers or edits a repository, sets a secret or a variable, adds a key
/// to the account or to a repository, or signs out. `sub`: the word after the command, for the
/// groups whose commands have commands of their own (`gh repo deploy-key add`).
///
/// CDXC:Autopilot 2026-12-01 SEE-ALSO: server/src/autopilot/config.rs (`GhCommands`, the user's words and the choices), server/src/server/autopilot_answers.rs (`classify_request`, where the choice is read). "Hold the risky ones" holds these; "Check them with the supervisor" also covers [`changes_things`].
pub(super) fn hard_to_undo(group: &str, command: &str, sub: Option<&Word>) -> bool {
    match (group, command) {
        // Releases have their own hard limit; an alias and an extension are gh's own, on
        // this computer; a search's or an API call's words are no commands.
        (
            "release" | "alias" | "extension" | "ext" | "extensions" | "api" | "search" | "help",
            _,
        ) => false,
        (_, "delete" | "remove" | "rm") => true,
        ("repo", "create" | "rename" | "archive" | "unarchive" | "transfer" | "edit") => true,
        // A key that may push to the repository, a link every issue number turns into:
        // anything but looking at them.
        ("repo", "deploy-key" | "autolink") => {
            sub.is_some_and(|sub| sub.expands || !matches!(sub.text.as_str(), "list" | "view"))
        }
        ("secret" | "variable", "set") => true,
        ("ssh-key" | "gpg-key", "add") => true,
        ("project", "item-delete" | "field-delete") => true,
        ("auth", "logout") => true,
        _ => false,
    }
}

/// Whether a `gh` command changes something on GitHub that is easier to put back: a pull
/// request or an issue closed, reopened, edited, locked, pinned or moved, a gist, a label or a
/// project board made or edited, a run cancelled or run again, a workflow turned on or off, a
/// fork made or brought up to date. (See [`hard_to_undo`] for the user's words.)
pub(super) fn changes_things(group: &str, command: &str) -> bool {
    matches!(
        (group, command),
        (
            "pr",
            "close" | "reopen" | "edit" | "ready" | "lock" | "unlock" | "update-branch" | "revert"
        ) | (
            "issue",
            "close"
                | "reopen"
                | "edit"
                | "lock"
                | "unlock"
                | "pin"
                | "unpin"
                | "transfer"
                | "develop"
        ) | ("gist", "create" | "edit" | "rename")
            | ("run", "cancel" | "rerun")
            | ("workflow", "enable" | "disable")
            | ("label", "create" | "edit" | "clone")
            | ("repo", "fork" | "sync")
            | (
                "project",
                "create"
                    | "edit"
                    | "close"
                    | "copy"
                    | "link"
                    | "unlink"
                    | "item-add"
                    | "item-create"
                    | "item-edit"
                    | "item-archive"
                    | "field-create"
                    | "mark-template"
            )
    )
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
        found.wait(leave && (unknown || sends || method.is_some()), Unread::Web);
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
        found.wait(leave && (!certain || method_open), Unread::Web);
        return;
    }
    if !reads {
        github_call(call, &sent, leave, found);
    }
    found.wait(leave && (!certain || method_open), Unread::Web);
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
    found.wait(
        leave && (unseen || (sent.contains("mutation") && !known)),
        Unread::Web,
    );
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
        found.wait(leave, Unread::Web);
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

/// `curl`, `wget` and the like. Only a call the reader follows to its end is judged: every
/// option is one this knows, there is one address, and no file of more options. Anything else
/// waits. A call that surely only reads crosses nothing, wherever it goes; one that changes
/// something at GitHub's API is held to the limit of what it does there; one that changes
/// something at an address the text does not give waits.
pub(super) fn web_call(name: &str, after: &[Word], runs: bool, found: &mut Found) {
    const FLAGS: &str = "sSLfiIvkNg46G#";
    const VALUED: &str = "HAeuomwbxUErCXdFT";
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
    // wget's. It takes a long option cut short, so only these, written out, are known.
    const WGET_FLAGS: &str = "qvcNS";
    const WGET_VALUED: &str = "OoPTtU";
    const WGET_LONG_FLAGS: [&str; 6] = [
        "--quiet",
        "--no-verbose",
        "--server-response",
        "--continue",
        "--verbose",
        "--no-check-certificate",
    ];
    const WGET_LONG_VALUED: [&str; 12] = [
        "--output-document",
        "--output-file",
        "--directory-prefix",
        "--timeout",
        "--tries",
        "--header",
        "--user-agent",
        "--method",
        "--post-data",
        "--post-file",
        "--body-data",
        "--body-file",
    ];
    let mut method: Option<(String, bool)> = None;
    let mut sends = false;
    let mut unknown = false;
    // The addresses it calls: their text as written, lowercased, and whether the shell fills
    // part of it in.
    let mut addresses: Vec<(String, bool)> = Vec::new();
    let mut at = 0;
    while let Some(word) = after.get(at) {
        let raw = word.raw.as_str();
        at += 1;
        if raw.len() < 2 || !raw.starts_with('-') {
            // A word the shell may split may turn into any option.
            unknown |= word.unknown && word.splits;
            // A word that starts with something the shell fills in may be an option
            // (`"$CFG"` holding `-K file`), and one it may split may be several.
            unknown |= word.starts_open || word.splits;
            addresses.push((word.text.clone(), word.unknown));
            continue;
        }
        unknown |= word.starts_open || word.splits;
        let next = after.get(at);
        let (flags, valued, long_flags, long_valued): (&str, &str, &[&str], &[&str]) = match name {
            "curl" => (FLAGS, VALUED, &LONG_FLAGS, &LONG_VALUED),
            "wget" => (WGET_FLAGS, WGET_VALUED, &WGET_LONG_FLAGS, &WGET_LONG_VALUED),
            // The others take a method as a word of its own (`http PUT …`); none of their
            // options is known here.
            _ => ("", "", &[], &[]),
        };
        // wget's `-nv`, `-nc`, `-np`: two letters that stand for one option.
        let attached = if name == "wget" { "n" } else { "" };
        for option in word_options(
            raw,
            next.map(|next| next.raw.as_str()),
            flags,
            valued,
            attached,
            long_flags,
            long_valued,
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
                        "X" | "--request" | "--method" => {
                            method = Some((value.to_ascii_lowercase(), open));
                        }
                        "d" | "F" | "T" | "--data" | "--data-raw" | "--data-binary"
                        | "--data-urlencode" | "--data-ascii" | "--json" | "--form"
                        | "--form-string" | "--upload-file" | "--post-data" | "--post-file"
                        | "--body-data" | "--body-file" => sends = true,
                        // An address given as an option's value is an address.
                        "--url" => addresses.push((value.to_ascii_lowercase(), open)),
                        _ => {}
                    }
                }
            }
        }
    }
    if !matches!(name, "curl" | "wget") {
        // `http PUT address field=value`.
        let changing = |(text, _): &(String, bool)| {
            matches!(text.as_str(), "put" | "post" | "patch" | "delete") || text.contains('=')
        };
        sends |= addresses.iter().any(changing);
    }
    // An option this does not know may write a file, name another address or read more
    // options from a file; more than one address is more than this follows; and a word that
    // starts with a variable may be an option.
    if runs && (unknown || addresses.len() != 1) {
        found.wait(true, Unread::Web);
    }
    let method_open = method.as_ref().is_some_and(|(_, open)| *open);
    let changes = sends
        || method_open
        || method
            .as_ref()
            .is_some_and(|(name, _)| !matches!(name.as_str(), "get" | "head"));
    if !changes {
        return;
    }
    let sent = after
        .iter()
        .map(|word| word.text.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    for (address, open) in &addresses {
        match github_path(address) {
            Some(call) => github_call(call, &sent, runs, found),
            // It changes something at an address the text does not give.
            None if *open => found.wait(runs, Unread::Web),
            // Somewhere else, which is no limit by itself.
            None => {}
        }
    }
    found.wait(runs && method_open, Unread::Web);
}
