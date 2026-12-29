//! Which shared pages have answers from outside that the user has not seen yet: the toast at the
//! bottom of the sidebar and the Inbox's line read it (`pageAnswers` of `/api/readNotificationFeed`).
//!
//! CDXC:Sharing 2026-12-29 DECISION:
//! User: "issue with share link for live page is that when someone answers i have to close and open it to see that answers came and we don't show notification about this we need even a toast bottom of the sidebar that stays shown there when answered". So one notice per page stands until its answers were seen on the page, and its toast until it is clicked or closed, also over a restart. A closed toast leaves the notice in the Inbox.
//!
//! CDXC:Sharing 2026-12-29 WHY:
//! It is no row of the notification feed: the feed keeps its 40 newest rows and reads a session's rows when its chat is opened, so a toast made of one would go away by itself. A name is a stranger's text, so what could turn the line around or hide in it is left out here, and it is only ever shown.
//! SEE-ALSO: people.rs (the page says its answers were seen), packages/gx-core/src/page_answer_notices.rs, apps/desktop/src/app/native_sidebar/page_answers_notice.rs, apps/mobile/app/src/notifications/pageAnswers.ts.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::draft_carry::newest_replacement;
use super::store::{is_page_gone, read_record_shared};

const FILE: &str = "page-answer-notices.json";
/// The pages that can stand here at once; the oldest goes first.
const MAX_PAGES: usize = 50;
/// The names kept for one page, as many as it keeps answers.
const MAX_NAMES: usize = 50;
const NAME_MAX_CHARS: usize = 32;
const TITLE_MAX_CHARS: usize = 120;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
struct Notice {
    /// Who answered since the user last looked, the latest first.
    names: Vec<String>,
    since_ms: i64,
    at_ms: i64,
    /// The user closed or clicked its toast.
    closed: bool,
}

type Notices = BTreeMap<String, Notice>;

/// When a page's answers were last seen, for an answer whose notice comes a moment after the open
/// page already showed it, and what that took away, for the Inbox's Undo.
#[derive(Default)]
struct Seen {
    at_ms: i64,
    took: Option<Notice>,
}

/// Held while the file is read and rewritten.
fn seen() -> MutexGuard<'static, HashMap<String, Seen>> {
    static SEEN: OnceLock<Mutex<HashMap<String, Seen>>> = OnceLock::new();
    SEEN.get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(|held| held.into_inner())
}

fn file(root: &Path) -> PathBuf {
    root.join(FILE)
}

fn read(root: &Path) -> Notices {
    std::fs::read(file(root))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn write(root: &Path, notices: &Notices) {
    if notices.is_empty() {
        let _ = std::fs::remove_file(file(root));
        return;
    }
    let text = json!(notices).to_string();
    if let Err(error) = crate::agent_folder_trust::files::write_atomically(&file(root), &text) {
        eprintln!("The notice about a shared page's answers was not kept: {error}");
    }
}

/// The page the user would look at: the newest version, where the answers came along.
fn current(root: &Path, id: &str) -> String {
    newest_replacement(root, id).unwrap_or_else(|| id.to_string())
}

/// `text` on one line without characters that are not seen or that turn the line around.
fn plain(text: &str, most: usize) -> String {
    let kept: String = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| {
            !c.is_control()
                && !matches!(*c as u32, 0xAD | 0x61C | 0x180E | 0x200B..=0x200F | 0x2028..=0x202E | 0x2060..=0x206F | 0xFEFF | 0xE0000..=0xE0FFF)
        })
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    if kept.chars().count() <= most {
        return kept;
    }
    let mut cut: String = kept.chars().take(most - 1).collect();
    cut.truncate(cut.trim_end().len());
    cut.push('\u{2026}');
    cut
}

/// `(projectId, sessionId)` of the chat the page belongs to.
fn owner(root: &Path, id: &str) -> (String, String) {
    let record = read_record_shared(root, id);
    let (project, session) = record
        .as_ref()
        .and_then(|record| record["sessionRef"].as_str())
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .unwrap_or_default();
    (project.unwrap_or_default(), session.unwrap_or_default())
}

fn is_muted(project_id: &str) -> bool {
    crate::inbox_list::mute_of(project_id, None) != (false, false)
}

/// Someone answered page `id` through its share link at `at_ms`. Whether there is something new to
/// tell: a muted project's page tells nothing, also not once it is unmuted.
pub(super) fn note(root: &Path, id: &str, by: &str, at_ms: i64) -> bool {
    let id = current(root, id);
    let seen = seen();
    if seen.get(&id).is_some_and(|seen| at_ms <= seen.at_ms) || is_muted(&owner(root, &id).0) {
        return false;
    }
    let mut notices = read(root);
    notices.retain(|id, _| !is_page_gone(root, id));
    let notice = notices.entry(id).or_insert_with(|| Notice {
        since_ms: at_ms,
        ..Notice::default()
    });
    let name = match plain(by, NAME_MAX_CHARS) {
        name if name.is_empty() => "Someone".to_string(),
        name => name,
    };
    let key = name.to_lowercase();
    notice.names.retain(|own| own.to_lowercase() != key);
    notice.names.insert(0, name);
    notice.names.truncate(MAX_NAMES);
    notice.at_ms = notice.at_ms.max(at_ms);
    notice.closed = false;
    while notices.len() > MAX_PAGES {
        let oldest = notices.iter().min_by_key(|(_, notice)| notice.at_ms);
        let Some(oldest) = oldest.map(|(id, _)| id.clone()) else {
            break;
        };
        notices.remove(&oldest);
    }
    write(root, &notices);
    true
}

/// The user saw what page `id` had at `as_of_ms`. Whether a notice went away.
pub(super) fn note_seen(root: &Path, id: &str, as_of_ms: i64) -> bool {
    // Never ahead of now, or answers still to come would be seen already.
    let as_of_ms = as_of_ms.min(chrono::Utc::now().timestamp_millis());
    let id = current(root, id);
    let mut seen = seen();
    let last = seen.entry(id.clone()).or_default();
    last.at_ms = last.at_ms.max(as_of_ms);
    let mut notices = read(root);
    let mut took = None;
    notices.retain(|own, notice| {
        let stays = notice.at_ms > as_of_ms || current(root, own) != id;
        if !stays {
            took = Some(notice.clone());
        }
        stays
    });
    if took.is_none() {
        return false;
    }
    last.took = took;
    write(root, &notices);
    true
}

/// The newest answer the notices of page `id` stand for.
pub(super) fn newest_at(root: &Path, id: &str) -> Option<i64> {
    let _held = seen();
    let id = current(root, id);
    (read(root).iter())
        .filter(|(own, _)| current(root, own) == id)
        .map(|(_, notice)| notice.at_ms)
        .max()
}

/// Seen was pressed in the Inbox: what its line stood for, not an answer still on its way.
pub(crate) fn note_answers_seen(state: &crate::server::AppState, id: &str) {
    let root = &state.paths.root_dir;
    let newest = newest_at(root, id);
    if newest.is_some_and(|at_ms| note_seen(root, id, at_ms)) {
        tell(state);
    }
}

/// Undo of that: the line stands in the Inbox again, without a new toast. Whether there was one.
pub(crate) fn bring_back_answers(state: &crate::server::AppState, id: &str) -> bool {
    let root = &state.paths.root_dir;
    let id = current(root, id);
    let mut seen = seen();
    let Some(mut notice) = seen.get_mut(&id).and_then(|seen| seen.took.take()) else {
        return false;
    };
    notice.closed = true;
    let mut notices = read(root);
    notices.entry(id).or_insert(notice);
    write(root, &notices);
    drop(seen);
    tell(state);
    true
}

/// When the first answer came that the user has not seen on page `id`.
pub(super) fn unseen_since(root: &Path, id: &str) -> Option<i64> {
    let _held = seen();
    let notices = read(root);
    if notices.is_empty() {
        return None;
    }
    let id = current(root, id);
    (notices.iter())
        .filter(|(own, _)| current(root, own) == id)
        .map(|(_, notice)| notice.since_ms)
        .min()
}

/// The toasts of these pages were closed, or clicked. Whether one stood.
pub(crate) fn close(root: &Path, ids: &[String]) -> bool {
    let _held = seen();
    let mut notices = read(root);
    let mut any = false;
    for (own, notice) in &mut notices {
        if !notice.closed && (ids.contains(own) || ids.contains(&current(root, own))) {
            notice.closed = true;
            any = true;
        }
    }
    if any {
        write(root, &notices);
    }
    any
}

/// "Sam", "Sam and Kim", "Sam and 2 others".
fn who(names: &[String]) -> String {
    match names {
        [] => "Someone".to_string(),
        [only] => only.clone(),
        [first, second] => format!("{first} and {second}"),
        [first, rest @ ..] => format!("{first} and {} others", rest.len()),
    }
}

/// What stands now, the latest first: `[{pageId, title, who, people, at, sinceMs, closed,
/// projectId, sessionId}]`. A page of a muted project is left out.
pub(crate) fn standing(root: &Path) -> Vec<Value> {
    let held = seen();
    let notices = read(root);
    drop(held);
    let mut pages: BTreeMap<String, Notice> = BTreeMap::new();
    for (id, notice) in notices {
        let page = pages.entry(current(root, &id)).or_insert_with(|| Notice {
            since_ms: notice.since_ms,
            closed: true,
            ..Notice::default()
        });
        for name in notice.names {
            let key = name.to_lowercase();
            if !page.names.iter().any(|own| own.to_lowercase() == key) {
                page.names.push(name);
            }
        }
        page.since_ms = page.since_ms.min(notice.since_ms);
        page.at_ms = page.at_ms.max(notice.at_ms);
        page.closed &= notice.closed;
    }
    let mut out: Vec<Value> = pages
        .into_iter()
        .filter_map(|(id, notice)| {
            let record = read_record_shared(root, &id)?;
            let (project_id, session_id) = owner(root, &id);
            if is_muted(&project_id) || is_page_gone(root, &id) {
                return None;
            }
            let title = plain(
                record["title"].as_str().unwrap_or_default(),
                TITLE_MAX_CHARS,
            );
            Some(json!({
                "pageId": id,
                "title": if title.is_empty() { "Live page" } else { title.as_str() },
                "who": who(&notice.names),
                "people": notice.names.len(),
                "at": notice.at_ms,
                "sinceMs": notice.since_ms,
                "closed": notice.closed,
                "projectId": project_id,
                "sessionId": session_id,
            }))
        })
        .collect();
    out.sort_by_key(|notice| std::cmp::Reverse(notice["at"].as_i64()));
    out
}

/// Tells every client that what stands here changed.
pub(super) fn tell(state: &crate::server::AppState) {
    crate::notification_feed::broadcast_notification_feed_changed(state);
    crate::inbox_list::hurry();
}

/// The page's address on this computer; an app on another one resolves it to its own way there.
pub(crate) fn local_page_url(state: &crate::server::AppState, id: &str) -> String {
    format!(
        "http://127.0.0.1:{}{}{id}",
        state.metadata.port,
        super::VISUAL_PAGE_ROUTE_PREFIX
    )
}

#[cfg(test)]
mod tests {
    use super::super::store::visual_pages_dir;
    use super::*;

    fn page_with(root: &Path, id: &str, record: Value) {
        let dir = visual_pages_dir(root);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(format!("{id}.html")), "<!doctype html>").unwrap();
        std::fs::write(dir.join(format!("{id}.json")), record.to_string()).unwrap();
    }

    fn page(root: &Path, id: &str, title: &str) {
        page_with(root, id, json!({ "title": title }));
    }

    fn id(number: u128) -> String {
        uuid::Uuid::from_u128(number).simple().to_string()
    }

    /// Every read is from the file, so what stands here also stands after a restart.
    #[test]
    fn a_notice_stands_until_the_answers_were_seen() {
        let dir = tempfile::tempdir().unwrap();
        let (root, own) = (dir.path(), id(0xa1));
        page(root, &own, "Pick a logo");
        assert!(note(root, &own, "Sam", 1_000));
        assert!(note(root, &own, "Kim", 2_000));
        assert!(
            note(root, &own, "sam", 3_000),
            "a changed answer tells again"
        );
        let stands = standing(root);
        assert_eq!(stands.len(), 1);
        assert_eq!(stands[0]["who"], "sam and Kim");
        assert_eq!(stands[0]["closed"], false);
        assert!(close(root, std::slice::from_ref(&own)));
        assert_eq!(standing(root)[0]["closed"], true, "the Inbox keeps it");
        assert!(note(root, &own, "Ada", 4_000));
        assert_eq!(standing(root)[0]["closed"], false);
        assert!(!note_seen(root, &own, 3_500), "Ada's came after that look");
        assert!(note_seen(root, &own, 4_000));
        assert!(standing(root).is_empty());
        assert!(!note(root, &own, "Ada", 4_000), "seen before it was told");
    }

    /// Someone answered an older version only what the newest no longer asks: nothing is carried
    /// over, so no answer on the newest page is as late as its notice.
    #[test]
    fn looking_at_the_newest_version_takes_an_older_ones_notice_away() {
        let dir = tempfile::tempdir().unwrap();
        let (root, old, new) = (dir.path(), id(0xd1), id(0xd2));
        page(root, &new, "Pick a logo");
        let record = json!({ "title": "Pick a logo", "replacedBy": { "id": new } });
        page_with(root, &old, record);
        assert!(note(root, &old, "Sam", 5_000));
        assert_eq!(standing(root)[0]["pageId"], new.as_str());
        let as_of = newest_at(root, &new).unwrap();
        assert!(note_seen(root, &new, as_of));
        assert!(standing(root).is_empty());
    }

    /// A name is a stranger's text, and anyone with the link can send many.
    #[test]
    fn strangers_cannot_flood_or_disguise_the_notice() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let own = id(0xb1);
        page(root, &own, "Pick\na\u{202e} logo");
        for number in 0..500 {
            note(root, &own, &format!("Visitor {number}"), 1_000 + number);
        }
        note(
            root,
            &own,
            "Eve\n\u{202e}\u{200b}<b>x</b> and a very long name on top",
            9_000,
        );
        let stands = standing(root);
        assert_eq!(stands.len(), 1);
        assert_eq!(stands[0]["title"], "Pick a logo");
        assert_eq!(stands[0]["people"], MAX_NAMES);
        let who = stands[0]["who"].as_str().unwrap();
        assert!(who.starts_with("Eve <b>x</b> and"), "{who}");
        assert!(who.ends_with("\u{2026} and 49 others"), "{who}");
        for number in 0..80_u128 {
            let other = id(0xc000 + number);
            page(root, &other, "Another");
            note(root, &other, "Sam", 10_000 + number as i64);
        }
        assert_eq!(standing(root).len(), MAX_PAGES);
    }
}
