//! A `#123` links to the project's own repository only when no other repository is named with it
//! (`transcript/other_repo_issues.rs`), in a message and on a question or Inbox card alike.

use ghostex_gx_chat_core::questions::form_links::word_runs;
use ghostex_gx_chat_core::transcript::issue_links::{resolve_desktop_links, resolve_issue_links};
use ghostex_gx_chat_core::transcript::native_markdown::native_markdown;
use serde_json::{json, Value};

const BASE: &str = "https://github.com/maddada/Ghostex/issues/";
const GITLAB: &str = "https://gitlab.freedesktop.org/xorg/xserver/-/work_items/1775";

/// A message as a chat draws it: projected by the core, then resolved against the project.
fn drawn(markdown: &str) -> String {
    resolve_issue_links(&native_markdown(markdown, false), Some(BASE)).into_owned()
}

/// The links a card's words open, `[words, address]`.
fn card_links(text: &str) -> Vec<(String, String)> {
    let runs = word_runs(text).unwrap_or(Value::Null);
    runs.as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| {
            let href = run["href"].as_str().map(str::to_string).or_else(|| {
                run["issue"]
                    .as_str()
                    .map(|number| format!("{BASE}{number}"))
            })?;
            Some((run["text"].as_str()?.to_string(), href))
        })
        .collect()
}

#[test]
fn a_markdown_link_keeps_its_own_address() {
    let text = format!("Filed upstream: [xorg/xserver #1775]({GITLAB}).");
    assert_eq!(drawn(&text), text);
    assert_eq!(
        card_links(&text),
        [("xorg/xserver #1775".into(), GITLAB.into())]
    );
}

#[test]
fn another_repository_named_without_its_address_stays_text() {
    let text = "xorg/xserver #1775 'Xwayland segfaults if keymap has no indicators'";
    assert_eq!(drawn(text), text);
    assert_eq!(card_links(text), []);
}

#[test]
fn another_repository_with_its_address_nearby_links_there() {
    let text = format!("xorg/xserver #1775 crashes Xwayland, see {GITLAB}");
    assert!(
        drawn(&text).starts_with(&format!("[xorg/xserver #1775]({GITLAB}) crashes")),
        "{}",
        drawn(&text)
    );
    assert_eq!(
        card_links(&text)[0],
        ("xorg/xserver #1775".into(), GITLAB.into())
    );

    // Another number in the same GitLab project goes to its issues.
    let text = format!("xorg/xserver #1700 is related to {GITLAB}");
    assert!(
        drawn(&text).starts_with(
            "[xorg/xserver #1700](https://gitlab.freedesktop.org/xorg/xserver/-/issues/1700)"
        ),
        "{}",
        drawn(&text)
    );
}

#[test]
fn github_shorthand_links_to_that_github_repository() {
    let text = "Same as zed-industries/zed#4012 upstream.";
    assert_eq!(
        drawn(text),
        "Same as [zed-industries/zed#4012](https://github.com/zed-industries/zed/issues/4012) upstream."
    );
    assert_eq!(
        card_links(text),
        [(
            "zed-industries/zed#4012".into(),
            "https://github.com/zed-industries/zed/issues/4012".into()
        )]
    );
}

#[test]
fn a_bare_number_beside_its_address_links_to_that_address() {
    let text = format!("Upstream report {GITLAB} (#1775) is still open.");
    assert!(
        drawn(&text).contains(&format!("([#1775]({GITLAB}))")),
        "{}",
        drawn(&text)
    );
}

#[test]
fn a_bare_number_alone_links_to_the_project() {
    let text = "Fixed in #1775 and #12.";
    assert_eq!(
        drawn(text),
        format!("Fixed in [#1775]({BASE}1775) and [#12]({BASE}12).")
    );
    assert_eq!(
        card_links(text),
        [
            ("#1775".into(), format!("{BASE}1775")),
            ("#12".into(), format!("{BASE}12"))
        ]
    );
}

#[test]
fn unprojected_desktop_text_follows_the_same_rule() {
    let text = "xorg/xserver #1775 and #3";
    assert_eq!(
        resolve_desktop_links(text, Some(BASE), true),
        format!("xorg/xserver #1775 and [#3]({BASE}3)")
    );
    assert_eq!(json!(card_links(text).len()), json!(1));
}

#[test]
fn an_escaped_number_beside_its_address_links_without_the_backslash() {
    let text = "See \\#12 at https://github.com/acme/lib/issues/12";
    assert!(
        drawn(text).starts_with("See [#12](https://github.com/acme/lib/issues/12) at"),
        "{}",
        drawn(text)
    );
}

#[test]
fn emphasis_between_the_name_and_the_number_still_names_the_repository() {
    let text = "xorg/xserver **#1775** crashes";
    assert!(!drawn(text).contains(BASE), "{}", drawn(text));
    let text = format!("xorg/xserver **#1775** crashes, see {GITLAB}");
    assert!(
        drawn(&text).contains(&format!("[#1775]({GITLAB})")),
        "{}",
        drawn(&text)
    );
}

#[test]
fn the_issue_number_is_found_after_its_kind_not_in_the_repository_name() {
    let text = "#12 https://github.com/acme/12/issues/12";
    assert!(
        drawn(text).starts_with("[#12](https://github.com/acme/12/issues/12)"),
        "{}",
        drawn(text)
    );
}
