//! A session's links list: every PR, GitHub issue and Linear ticket the session is linked to, on
//! two lines each, with the chat's suggestions below. The header's "+N" dropdown and the floating
//! card a hovered sidebar row opens both draw it (the titlebar popup plumbing hosts the dropdown,
//! window/session_links_card.rs the card; the web build draws the card in its own page).
//!
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User: "i also want the user to be able to click on an x icon button (twice to confirm) to hide the link". The first click on an entry's × arms it for three seconds (it turns red, CDXC:SessionLinks 2026-11-04 at `render_remove_button`); a second click removes the link, and it never joins the session again by itself (server/src/session_links/store.rs).
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User: a PR or issue URL the chat only mentioned is offered under Suggested ("suggest") with a Link button, rather than linked by itself.
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User: "when a link is gone i see that i can't bring it back why not?", "i mean when i hit x button twice on it". A collapsed "Removed (N)" group at the bottom lists every removed link with Restore (`/api/restoreSessionLink`). The "Removed · Undo" row that stood in for a just-removed link is gone (CDXC:SessionLinks 2026-10-27 in packages/gx-core/src/sidebar_view/links.rs, `without_removed`): the link leaves its group at once and leads Removed.
//! CDXC:SessionLinks 2026-10-27 DECISION:
//! User: "also the height of the row that has "undo" is bigger than the other rows, just wanted to note this is wrong". Every row is the height of a plain link row (one line or two); a button in it (pin, ×, Link, Restore) is sized to fit the row (`BUTTON_HEIGHT`) and never grows it.
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User: "can u pls make all the sections in these cards colapsible with chevron? please add this for pr and github issues etc (the headers there". Every group header has the same chevron and folds on a click, keeping its count. The folded groups are one app-wide choice per group (`sessionLinksFoldedGroups`), kept across sessions and restarts in the settings file the way the chat keeps its zoom; the phone keeps its own (SessionLinksSheet.tsx).
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User picked "B. Open work first, finished work folded" for the links card's height: the list leads with an "Open N" group of the links that still need something, merged and closed links sit in one group folded until opened, named "Merged / Closed N" (the user's "also please make it "Merged / Closed" like that"), then Suggested and Removed (folded) as before. This replaces the Pull requests / GitHub issues / Linear sections, in the card, the header's "+N" dropdown and the phone's sheet alike. With it came "Fit what's shown": the list measures what is actually shown (a folded group is its header line) and its window resizes when a group folds or opens. And "Half the window's height": past half the window's height the list scrolls inside the card under its fixed header.
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User: "make suggested and removed also have the same look as other ones (2 rows)". Suggested and Removed entries use the same two-line row as linked ones (number, title and state, then "Mentioned in the chat" or where a removed link came from, server/src/session_links/presentation.rs), with Link or Restore where the × sits and no dashed box.
//! CDXC:SessionLinks 2026-10-24 DECISION:
//! User: "for the linked issues/prs/linear i want to be able to pin a few so they appear on top under "pinned" and they always appear in the sidebar. this is so i can pin the main pr/issue for each thread". Each linked entry has a pin button beside its × (`/api/pinSessionLink`), and a Pinned group leads the list above Open, pinned issues and Linear tickets before pinned PRs (gxserver's order, server/src/session_links/presentation.rs).
//! CDXC:SessionLinks 2026-10-24 WHY:
//! The list opens from a click or a hover the app is still handling, and opening a window draws it at once, so a list that read the app while drawing crashed Ghostex ("cannot read GhostexGpuiApp while it is already being updated"). The opener hands the list in, and later changes arrive through the observer, which runs after the app's update.

//! CDXC:SessionLinks 2026-12-03 DECISION:
//! User picked from the PR actions page (Q5910 "Buttons on the row", Q5911 "Merge button plus menu", Q5912 "In the menu"): an open PR whose checks fail shows Fix, one whose branch conflicts shows Resolve, both always on the row; a PR ready to go in shows Merge on the row (a draft shows Ready); the hovered row's ⋯ opens a menu with Watch this PR (ticked while watched), Merge or Ready for review, and Close PR. A watched PR shows a small eye after its number. Merge and Close ask for a second click, the way × does. Fix and Resolve put a task in the chat box (gx_store/session_links.rs) and close the list.

use crate::app::link_menu::LinkMenuExt as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Pixels, Render, ScrollHandle, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use gpui_component::{ElementExt as _, h_flex, v_flex};
use serde_json::json;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use super::link_chips::{
    open_session_link_command, session_link_glyph_icon, session_link_tone_color,
    sidebar_style_tooltip,
};
use super::tooltips::{SidebarTooltipSpan, sidebar_tooltip, tooltip_with_gap};
use crate::GhostexGpuiApp;
use crate::app::helpers::*;
use ghostex_gx_core::{
    CoordinatorMergedWorktree, CoordinatorMergedWorktrees, SUGGESTED_SHOWN_FIRST, SessionKey,
    SessionLink, SessionLinkTone, SessionLinks,
};

/// The `hovered` and `armed` key of a section header's ×, which no link's key can equal.
/// Pinned (unpin first) and Removed (stays folded with per-link Restore) have no ×.
fn section_header_key(section: &'static str) -> Option<&'static str> {
    match section {
        "open" => Some("group:open"),
        "loading" => Some("group:loading"),
        "finished" => Some("group:finished"),
        "suggested" => Some("group:suggested"),
        _ => None,
    }
}

/// How long a × waits for its confirming click.
const REMOVE_ARMED_FOR: Duration = Duration::from_secs(3);
/// How long a removed link stays out of the list without gxserver publishing its removal; past it
/// the list shows what gxserver says again (the removal failed, and said so in a toast).
const REMOVAL_PENDING_FOR: Duration = Duration::from_secs(10);
pub(crate) const SESSION_LINKS_LIST_WIDTH: f32 = 440.0;
/// The floating card beside the sidebar is narrower than the header's dropdown.
pub(crate) const SESSION_LINKS_CARD_WIDTH: f32 = 380.0;
const HEADER_HEIGHT: f32 = 38.0;
const SECTION_HEIGHT: f32 = 24.0;
const ROW_HEIGHT: f32 = 46.0;
/// A row with nothing on its second line.
const ONE_LINE_ROW_HEIGHT: f32 = 30.0;
/// The watch line under a PR's row ("Watching · told the agent 5 min ago", issue #1736).
const WATCH_LINE_HEIGHT: f32 = 15.0;
/// Every button a row carries; it sits 6px under the row's top, so it fits a one-line row.
const BUTTON_HEIGHT: f32 = 20.0;
const ROW_TOP_PADDING: f32 = 6.0;
const _: () = assert!(ROW_TOP_PADDING + BUTTON_HEIGHT <= ONE_LINE_ROW_HEIGHT);
/// "This session has no links."
const EMPTY_HEIGHT: f32 = 40.0;
/// A PR row's ⋯ menu, drawn in the list under its row: one item, a separator, the padding and
/// border around them.
const MENU_ITEM_HEIGHT: f32 = 24.0;
const MENU_SEPARATOR_HEIGHT: f32 = 9.0;
const MENU_CHROME_HEIGHT: f32 = 4.0 * 2.0 + 2.0;
const MENU_WIDTH: f32 = 200.0;

/// What a PR row's ⋯ menu holds, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PullRequestMenuItem {
    Watch,
    Separator,
    Merge,
    Ready,
    Close,
}

fn pull_request_menu_items(link: &SessionLink) -> Vec<PullRequestMenuItem> {
    use PullRequestMenuItem::*;
    vec![
        Watch,
        Separator,
        if link.is_draft() { Ready } else { Merge },
        Close,
    ]
}

/// The menu's height in the list.
fn pull_request_menu_height(link: &SessionLink) -> f32 {
    MENU_CHROME_HEIGHT
        + pull_request_menu_items(link)
            .iter()
            .map(|item| match item {
                PullRequestMenuItem::Separator => MENU_SEPARATOR_HEIGHT,
                _ => MENU_ITEM_HEIGHT,
            })
            .sum::<f32>()
}

/// The row an armed key belongs to: `merge:<key>` and `close:<key>` arm a PR's Merge and Close.
fn armed_row(armed: &str) -> &str {
    armed
        .strip_prefix("merge:")
        .or_else(|| armed.strip_prefix("close:"))
        .unwrap_or(armed)
}

/// Where a list is shown, which decides what closing it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SessionLinksListHost {
    /// The header's "+N" dropdown.
    Dropdown,
    /// The card a hovered sidebar row opens.
    Card,
}

/// The list's height for what it shows: a folded group is its header line, an open one its rows
/// too. The host caps it (half the window for the card).
pub(crate) fn session_links_list_height(
    links: Option<&SessionLinks>,
    merged: &CoordinatorMergedWorktrees,
    folded: &[String],
) -> f32 {
    session_links_list_height_showing(links, merged, folded, false)
}

/// `session_links_list_height`, with every suggestion shown (`all_suggested`) or the first
/// `SUGGESTED_SHOWN_FIRST` and the "Show all" row.
fn session_links_list_height_showing(
    links: Option<&SessionLinks>,
    merged: &CoordinatorMergedWorktrees,
    folded: &[String],
    all_suggested: bool,
) -> f32 {
    if links.is_none() && merged.is_empty() {
        return HEADER_HEIGHT + 60.0;
    }
    let empty_links = SessionLinks::default();
    let links = links.unwrap_or(&empty_links);
    let open = |group: &str| !folded.iter().any(|folded| folded == group);
    // The body's children, which sit 2px apart.
    let mut children: Vec<f32> = Vec::new();
    for (group, _) in SESSION_LINK_GROUPS {
        if group == "finished" && !merged.is_empty() {
            children.push(SECTION_HEIGHT);
            if open("mergedWorktrees") {
                for _ in &merged.items {
                    children.push(ROW_HEIGHT);
                }
                if merged.auto_cleaned > 0 {
                    children.push(ONE_LINE_ROW_HEIGHT);
                }
            }
        }
        let rows: Vec<f32> = links
            .items
            .iter()
            .filter(|item| link_in_group(item, group))
            .map(entry_height)
            .collect();
        if rows.is_empty() {
            continue;
        }
        children.push(SECTION_HEIGHT);
        if open(group) {
            children.extend(rows);
        }
    }
    if !links.suggested.is_empty() {
        children.push(SECTION_HEIGHT);
        if open("suggested") {
            let shown = suggestions_shown(links.suggested.len(), all_suggested);
            children.extend(
                links.suggested[..shown]
                    .iter()
                    .map(|suggestion| entry_height(&suggestion.as_link())),
            );
            if links.suggested.len() > SUGGESTED_SHOWN_FIRST {
                children.push(SECTION_HEIGHT);
            }
        }
    }
    let removed: Vec<f32> = links
        .removed
        .iter()
        .map(|link| entry_height(&link.as_link()))
        .collect();
    if !removed.is_empty() {
        children.push(if open("removed") {
            SECTION_HEIGHT + removed.iter().map(|row| row + 2.0).sum::<f32>()
        } else {
            SECTION_HEIGHT
        });
    }
    if links.items.is_empty() && links.suggested.is_empty() && merged.is_empty() {
        children.push(EMPTY_HEIGHT);
    }
    let gaps = children.len().saturating_sub(1) as f32 * 2.0;
    // The header, the scroll area's 6px padding top and bottom, and the 1px border.
    HEADER_HEIGHT + 12.0 + 2.0 + children.iter().sum::<f32>() + gaps
}

/// How many of `count` suggestions the list draws.
fn suggestions_shown(count: usize, all_suggested: bool) -> usize {
    if all_suggested {
        count
    } else {
        count.min(SUGGESTED_SHOWN_FIRST)
    }
}

/// The clear space a row's card needs so it opens beyond the row rather than over its buttons:
/// `(top, bottom)` padding for the card, one of them the distance from the pointer to the row's
/// near edge and the other zero. The card opens below the row when the window has room for it
/// there, else above.
///
/// CDXC:SessionLinks 2026-10-24 WHY:
/// A GPUI tooltip opens at the pointer, which on a row sits level with the row's own pin and ×, so the card started over them. The gap moves the card's start past the row's edge; the room is estimated from the text because the card's size is only known once it is laid out.
fn row_card_gaps(row: Bounds<Pixels>, text: &str, window: &Window) -> (f32, f32) {
    let pointer = f32::from(window.mouse_position().y);
    let (top, bottom) = (f32::from(row.top()), f32::from(row.bottom()));
    // About 40 characters to a line of the 340px card at 12.5px, 17px a line, its padding.
    let estimated: f32 = text
        .lines()
        .enumerate()
        .map(|(index, line)| {
            if index == 0 {
                (line.chars().count() as f32 / 40.0).ceil().max(1.0) * 17.0
            } else {
                15.0
            }
        })
        .sum::<f32>()
        + 24.0;
    let window_height = f32::from(window.viewport_size().height);
    if bottom + estimated + 6.0 <= window_height || top < estimated + 6.0 {
        ((bottom - pointer + 2.0).max(0.0), 0.0)
    } else {
        (0.0, (pointer - top + 2.0).max(0.0))
    }
}

/// The tallest the card or the "+N" dropdown grows: half the window, past which the list scrolls
/// under its fixed header.
pub(crate) fn session_links_max_height(window_height: f32) -> f32 {
    (window_height / 2.0).max(80.0)
}

/// An entry's row: two lines, or one when its second line has nothing to say, and the watch line
/// under them when the PR is watched here or elsewhere.
fn entry_height(link: &SessionLink) -> f32 {
    let lines = if link.detail_line().is_empty() {
        ONE_LINE_ROW_HEIGHT
    } else {
        ROW_HEIGHT
    };
    match link.watch_line(watch_clock_ms()) {
        // An error wraps to a second line, so the command that fixes it is never cut off.
        Some((_, true)) => lines + 2.0 * WATCH_LINE_HEIGHT,
        Some(_) => lines + WATCH_LINE_HEIGHT,
        None => lines,
    }
}

/// Now, for the watch line's "told the agent 5 min ago" (web_time, so the web build has a clock).
fn watch_clock_ms() -> i64 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as i64)
        .unwrap_or_default()
}

/// The link groups in list order: id and title. Pinned leads (CDXC:SessionLinks 2026-10-24 in
/// server/src/session_links/store.rs); Open, Loading and Merged / Closed hold the rest. A link
/// never read yet waits under Loading, so Open only lists what is known to be open and agrees
/// with the header's "N open" (server/src/session_links/presentation.rs `entry_value`).
const SESSION_LINK_GROUPS: [(&str, &str); 4] = [
    ("pinned", "Pinned"),
    ("open", "Open"),
    ("loading", "Loading"),
    ("finished", "Merged / Closed"),
];

/// Whether a link belongs to the group `group` of `SESSION_LINK_GROUPS`.
fn link_in_group(link: &SessionLink, group: &str) -> bool {
    match group {
        "pinned" => link.pinned,
        "loading" => !link.pinned && link.loading,
        "open" => !link.pinned && !link.loading && !link.finished,
        _ => !link.pinned && !link.loading && link.finished,
    }
}

pub(crate) struct SessionLinksList {
    main_app: gpui::WeakEntity<GhostexGpuiApp>,
    key: SessionKey,
    host: SessionLinksListHost,
    /// The entry whose × was clicked once, waiting for the second click.
    armed: Option<String>,
    /// The entry under the pointer: only it shows its pin and ×.
    hovered: Option<String>,
    /// The PR whose ⋯ menu is open, by key.
    menu_open: Option<String>,
    /// Links removed here whose removal gxserver has not published yet: they are already drawn
    /// under Removed (gx-core `SessionLinks::without_removed`).
    removing: Vec<String>,
    /// The groups folded shut, by id (`open`, `finished`, `suggested`, `removed`), as
    /// `sessionLinksFoldedGroups` says.
    folded: Vec<String>,
    /// Whether Suggested shows unfolded for this open of the list, over the saved fold: set when
    /// the list opens on 2 or fewer linked links (gx-core `SUGGESTED_OPEN_UP_TO_LINKED`) and by
    /// the person's own fold or unfold, until the list closes.
    suggested_open: Option<bool>,
    /// "Show all" was clicked under Suggested: every suggestion shows until "Show fewer".
    all_suggested: bool,
    /// The tallest the list's own window may grow; past it the list scrolls.
    max_height: f32,
    /// The height the list last gave its window.
    fitted_height: Option<f32>,
    scroll: ScrollHandle,
    /// The user's Tooltip Delay, which the rows' cards wait as the sidebar's tooltips do. Read
    /// from the app by the observer, never while drawing.
    tooltip_delay: Duration,
    /// The list this draws, kept here rather than read from the app while drawing.
    links: Option<SessionLinks>,
    /// Merged worktrees of a coordinator's threads waiting for Clean up / Keep (and any
    /// auto-cleaned count for Undo). Empty for non-coordinators or when none remain.
    merged: CoordinatorMergedWorktrees,
    _observe: Option<gpui::Subscription>,
}

impl SessionLinksList {
    /// `links` and `merged` are the session's state as the app has it when the list opens.
    pub(crate) fn new(
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        key: SessionKey,
        host: SessionLinksListHost,
        links: Option<SessionLinks>,
        merged: CoordinatorMergedWorktrees,
        max_height: f32,
        cx: &mut Context<Self>,
    ) -> Self {
        // The list follows the session while it is open: a link the background pass finds, a
        // check that turns red, a removal, or a merged worktree cleaned up or kept.
        let observe = main_app.upgrade().map(|app| {
            cx.observe(&app, |list: &mut Self, app, cx| {
                let links = app.read(cx).session_links_of(&list.key);
                let merged = app.read(cx).merged_worktrees_of(&list.key);
                let folded = folded_session_link_groups();
                let delay = app.read(cx).configured_tooltip_delay();
                // A removal gxserver has published needs no holding any more.
                if let Some(links) = &links {
                    list.removing.retain(|key| {
                        links.items.iter().any(|link| &link.key == key)
                            || links.suggested.iter().any(|link| &link.key == key)
                    });
                }
                if list.suggested_open.is_none() && list.links.is_none() {
                    list.suggested_open = suggested_open_on_open(links.as_ref());
                }
                if links != list.links
                    || merged != list.merged
                    || folded != list.folded
                    || delay != list.tooltip_delay
                {
                    list.links = links;
                    list.merged = merged;
                    list.folded = folded;
                    list.tooltip_delay = delay;
                    cx.notify();
                }
            })
        });
        Self {
            main_app,
            key,
            host,
            armed: None,
            hovered: None,
            menu_open: None,
            removing: Vec::new(),
            folded: folded_session_link_groups(),
            suggested_open: suggested_open_on_open(links.as_ref()),
            all_suggested: false,
            max_height,
            fitted_height: None,
            scroll: ScrollHandle::new(),
            tooltip_delay: Duration::from_millis(500),
            links,
            merged,
            _observe: observe,
        }
    }

    /// Whether the pointer moved off the row of the armed ×, Merge or Close, which lets it go.
    fn armed_lets_go(&self) -> bool {
        self.armed
            .as_deref()
            .is_some_and(|armed| Some(armed_row(armed)) != self.hovered.as_deref())
    }

    /// Arms `armed_key` for `REMOVE_ARMED_FOR`, or returns `true` when it already was (the
    /// confirming click), letting it go.
    fn arm_or_confirm(&mut self, armed_key: String, cx: &mut Context<Self>) -> bool {
        if self.armed.as_deref() == Some(armed_key.as_str()) {
            self.armed = None;
            cx.notify();
            return true;
        }
        self.armed = Some(armed_key.clone());
        cx.spawn(async move |list, cx| {
            cx.background_executor().timer(REMOVE_ARMED_FOR).await;
            let _ = list.update(cx, |list, cx| {
                if list.armed.as_deref() == Some(&armed_key) {
                    list.armed = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        false
    }

    /// Merge, Ready for review or Close on a PR.
    fn run_pull_request_action(&mut self, key: &str, action: &str, cx: &mut Context<Self>) {
        self.menu_open = None;
        let sidebar_id = self.key.to_sidebar_session_id();
        self.send(
            json!({
                "type": "sessionPullRequestAction",
                "sessionId": sidebar_id,
                "key": key,
                "action": action,
            }),
            cx,
        );
        cx.notify();
    }

    fn close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host;
        let _ = self.main_app.update(cx, |app, cx| {
            app.close_session_links_host(host, window, cx);
        });
    }

    fn send(&self, command: serde_json::Value, cx: &mut Context<Self>) {
        let _ = self.main_app.update(cx, |app, cx| {
            app.dispatch_native_sidebar_ui(command, cx);
        });
    }

    fn click_remove(&mut self, key: String, cx: &mut Context<Self>) {
        self.click_remove_keys(key.clone(), vec![key], cx);
    }

    /// The × of a section header (`open`, `loading`, `finished`, `suggested`): removes every link
    /// in that section (including suggestions hidden under "Show all") on the same two clicks as
    /// one row's ×.
    ///
    /// CDXC:SessionLinks 2026-11-09 DECISION:
    /// User (of the Links list's "Suggested 2" header): "add x button that appears here so that i can click twice to remove all the suggested ones". A × at the header's right end, shown while the pointer is on the header (like a row's), arms on the first click (soft red, "Remove all?") and removes every suggestion on the second within three seconds; moving off the header lets go. They go to Removed like one row's ×, so Restore brings each back. Each is the existing `removeSessionLink` of that suggestion (gxserver's `dismiss_suggestion`), sent in turn by `removeSessionLinks`.
    /// CDXC:SessionLinks 2026-12-01 DECISION:
    /// User (Q5621 "no-x", Q5622 "ship"): extend the same hover two-click × to Open, Loading and Merged / Closed; Pinned (unpin first) and Removed (keeps per-link Restore and auto-relink suppression) stay without one.
    fn click_remove_all_in_section(&mut self, section: &'static str, cx: &mut Context<Self>) {
        let Some(header_key) = section_header_key(section) else {
            return;
        };
        let keys: Vec<String> = self
            .shown_links()
            .map(|links| {
                if section == "suggested" {
                    links
                        .suggested
                        .iter()
                        .map(|link| link.key.clone())
                        .collect()
                } else {
                    links
                        .items
                        .iter()
                        .filter(|item| link_in_group(item, section))
                        .map(|link| link.key.clone())
                        .collect()
                }
            })
            .unwrap_or_default();
        if keys.is_empty() {
            return;
        }
        self.click_remove_keys(header_key.to_string(), keys, cx);
    }

    /// A first click on `armed_key` arms it; a second removes `keys` (one link's key, or every
    /// link in a section).
    fn click_remove_keys(&mut self, armed_key: String, keys: Vec<String>, cx: &mut Context<Self>) {
        if self.armed.as_deref() == Some(&armed_key) {
            self.armed = None;
            self.hovered = None;
            let sidebar_id = self.key.to_sidebar_session_id();
            for key in &keys {
                if !self.removing.contains(key) {
                    self.removing.push(key.clone());
                }
            }
            if let [key] = keys.as_slice() {
                self.send(
                    json!({ "type": "removeSessionLink", "sessionId": sidebar_id, "key": key }),
                    cx,
                );
            } else {
                self.send(
                    json!({ "type": "removeSessionLinks", "sessionId": sidebar_id, "keys": keys }),
                    cx,
                );
            }
            cx.spawn(async move |list, cx| {
                cx.background_executor().timer(REMOVAL_PENDING_FOR).await;
                let _ = list.update(cx, |list, cx| {
                    let before = list.removing.len();
                    list.removing.retain(|pending| !keys.contains(pending));
                    if list.removing.len() != before {
                        cx.notify();
                    }
                });
            })
            .detach();
        } else {
            self.armed = Some(armed_key.clone());
            cx.spawn(async move |list, cx| {
                cx.background_executor().timer(REMOVE_ARMED_FOR).await;
                let _ = list.update(cx, |list, cx| {
                    if list.armed.as_deref() == Some(&armed_key) {
                        list.armed = None;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// A linked entry: its row with its pin and the × that removes it.
    ///
    /// CDXC:SessionLinks 2026-10-24 DECISION:
    /// User: "please don't show the x or pin icon unless i hover on that link", "please don't use this pin icon, there's another nicer one tat i like", "if we pin a thread then keep the pin icon shown in that case and make it filled". The pin and × show only while the pointer is on the row (or while its × waits for the second click); a pinned link always shows its pin, filled. The pin is the outline and filled pair the sidebar's account usage button uses (`pin-outline.svg`, `pin-filled.svg`).
    fn render_row(&self, link: &SessionLink, cx: &mut Context<Self>) -> AnyElement {
        let hovered = self.hovered.as_deref() == Some(link.key.as_str());
        let armed = self.armed.as_deref() == Some(link.key.as_str());
        let sidebar_id = self.key.to_sidebar_session_id();
        let key = link.key.clone();
        let pin = !link.pinned;
        let pin_button = Self::icon_button(
            format!("session-link-pin-{}", link.key),
            if link.pinned {
                "titlebar/pin-filled.svg"
            } else {
                "titlebar/pin-outline.svg"
            },
            if link.pinned {
                "Unpin"
            } else {
                "Pin to the top"
            },
            move |list, _, _, cx| {
                list.send(
                    json!({
                        "type": "pinSessionLink",
                        "sessionId": sidebar_id,
                        "key": key,
                        "pinned": pin,
                    }),
                    cx,
                );
            },
            cx,
        );
        // CDXC:SessionLinks 2026-10-24 DECISION: User: "please don't show x to remove link that's pinned". A pinned link has no ×; unpin it first to remove it.
        let remove =
            (!link.pinned && (hovered || armed)).then(|| self.render_remove_button(link, cx));
        let menu_open = self.menu_open.as_deref() == Some(link.key.as_str());
        let more = (link.offers_pull_request_actions() && (hovered || menu_open))
            .then(|| self.render_more_button(link, menu_open, cx));
        let actions = h_flex()
            .flex_shrink_0()
            .gap(px(2.0))
            .children(self.render_pull_request_buttons(link, cx))
            .children(more)
            .when(hovered || armed || link.pinned, |actions| {
                actions.child(pin_button)
            })
            .children(remove)
            .into_any_element();
        self.render_entry(link, actions, cx)
    }

    /// The buttons an open PR always shows when they apply (Q5910, Q5911): Fix, Resolve, then
    /// Merge (or Ready for review on a draft).
    fn render_pull_request_buttons(
        &self,
        link: &SessionLink,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut buttons = Vec::new();
        let sidebar_id = self.key.to_sidebar_session_id();
        for (kind, label, tooltip, shown) in [
            (
                "fix",
                "Fix",
                "Put a task to fix the failing checks in the chat box",
                link.offers_fix(),
            ),
            (
                "resolve",
                "Resolve",
                "Put a task to resolve the conflicts in the chat box",
                link.offers_resolve(),
            ),
        ] {
            if !shown {
                continue;
            }
            let key = link.key.clone();
            let sidebar_id = sidebar_id.clone();
            buttons.push(Self::text_button(
                format!("session-link-{kind}-{}", link.key),
                None,
                label,
                tooltip.to_string(),
                false,
                move |list, _, window, cx| {
                    list.send(
                        json!({
                            "type": "sessionPullRequestTask",
                            "sessionId": sidebar_id,
                            "key": key,
                            "kind": kind,
                        }),
                        cx,
                    );
                    list.close(window, cx);
                },
                cx,
            ));
        }
        if link.offers_pull_request_actions() && link.is_draft() {
            let key = link.key.clone();
            buttons.push(Self::text_button(
                format!("session-link-ready-{}", link.key),
                None,
                "Ready",
                "Mark ready for review".to_string(),
                false,
                move |list, _, _, cx| list.run_pull_request_action(&key, "ready", cx),
                cx,
            ));
        } else if link.offers_merge_button() {
            let armed_key = format!("merge:{}", link.key);
            let armed = self.armed.as_deref() == Some(armed_key.as_str());
            let key = link.key.clone();
            buttons.push(Self::text_button(
                format!("session-link-merge-{}", link.key),
                Some("titlebar/git-merge.svg"),
                if armed { "Confirm" } else { "Merge" },
                if armed {
                    "Click again to merge".to_string()
                } else {
                    "Merge this PR".to_string()
                },
                armed,
                move |list, _, _, cx| {
                    if list.arm_or_confirm(armed_key.clone(), cx) {
                        list.run_pull_request_action(&key, "merge", cx);
                    }
                },
                cx,
            ));
        }
        buttons
    }

    /// A small bordered text button on a row (Fix, Resolve, Merge, Ready); `armed` gives it the
    /// soft red of an armed ×.
    #[allow(clippy::too_many_arguments)]
    fn text_button(
        id: String,
        icon: Option<&'static str>,
        label: &'static str,
        tooltip: String,
        armed: bool,
        on_click: impl Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let red = session_link_tone_color(SessionLinkTone::Closed);
        let ink: gpui::Hsla = if armed {
            red
        } else {
            chrome_ink().opacity(0.9).into()
        };
        let aria = tooltip.clone();
        h_flex()
            .id(gpui::SharedString::from(id))
            .flex_shrink_0()
            .h(px(BUTTON_HEIGHT))
            .px(px(7.0))
            .gap(px(4.0))
            .items_center()
            .rounded(px(5.0))
            .border_1()
            .border_color(chrome_ink().opacity(0.14))
            .bg(if armed {
                red.opacity(0.16)
            } else {
                chrome_ink().opacity(0.06).into()
            })
            .hover(|button| {
                button.bg(chrome_ink()
                    .opacity(0.06 + crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
            })
            .cursor_pointer()
            .text_size(px(11.5))
            .text_color(ink)
            .whitespace_nowrap()
            .role(gpui::Role::Button)
            .aria_label(aria)
            .children(icon.map(|icon| titlebar_svg_icon(icon, 11.0, ink)))
            .child(label)
            .tooltip(move |window, cx| sidebar_style_tooltip(tooltip.clone(), window, cx))
            .on_click(cx.listener(move |list, event, window, cx| {
                cx.stop_propagation();
                on_click(list, event, window, cx);
            }))
            .into_any_element()
    }

    /// The ⋯ that opens a PR row's menu.
    fn render_more_button(
        &self,
        link: &SessionLink,
        open: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = link.key.clone();
        h_flex()
            .id(gpui::SharedString::from(format!(
                "session-link-more-{}",
                link.key
            )))
            .flex_shrink_0()
            .h(px(BUTTON_HEIGHT))
            .px(px(4.0))
            .items_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .when(open, |button| button.bg(chrome_ink().opacity(0.12)))
            .hover(|button| {
                button
                    .bg(chrome_ink()
                        .opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
            })
            .role(gpui::Role::Button)
            .aria_label("More actions")
            .child(titlebar_svg_icon(
                "titlebar/dots.svg",
                13.0,
                chrome_ink().opacity(0.7).into(),
            ))
            .tooltip(|window, cx| sidebar_style_tooltip("More actions".to_string(), window, cx))
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.menu_open = if list.menu_open.as_deref() == Some(key.as_str()) {
                    None
                } else {
                    Some(key.clone())
                };
                cx.notify();
            }))
            .into_any_element()
    }

    /// A PR row's ⋯ menu, drawn in the list right under its row so the list's window never clips
    /// it: Watch this PR, then Merge (Ready for review on a draft) and Close PR.
    fn render_pull_request_menu(&self, link: &SessionLink, cx: &mut Context<Self>) -> AnyElement {
        let red = session_link_tone_color(SessionLinkTone::Closed);
        let sidebar_id = self.key.to_sidebar_session_id();
        let hover_key = link.key.clone();
        let mut menu = v_flex()
            .id(gpui::SharedString::from(format!(
                "session-link-menu-{}",
                link.key
            )))
            .w(px(MENU_WIDTH))
            .h(px(pull_request_menu_height(link)))
            .p(px(4.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .bg(popup_menu_surface())
            // The menu counts as its row, so an armed Close holds while the pointer is on it.
            .on_hover(cx.listener(move |list, hovered: &bool, _, cx| {
                if *hovered {
                    list.hovered = Some(hover_key.clone());
                } else if list.hovered.as_deref() == Some(hover_key.as_str()) {
                    list.hovered = None;
                }
                if list.armed_lets_go() {
                    list.armed = None;
                }
                cx.notify();
            }));
        for item in pull_request_menu_items(link) {
            let key = link.key.clone();
            let (icon, label, ink, on_click): (
                Option<&'static str>,
                String,
                gpui::Hsla,
                Box<dyn Fn(&mut Self, &mut Window, &mut Context<Self>)>,
            ) = match item {
                PullRequestMenuItem::Separator => {
                    menu = menu.child(
                        div()
                            .h(px(MENU_SEPARATOR_HEIGHT))
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .px(px(6.0))
                            .child(
                                div()
                                    .h(px(1.0))
                                    .w_full()
                                    .bg(titlebar_popup_menu_border_color()),
                            ),
                    );
                    continue;
                }
                PullRequestMenuItem::Watch => {
                    let watched = link.watched;
                    let sidebar_id = sidebar_id.clone();
                    (
                        watched.then_some("titlebar/check.svg"),
                        "Watch this PR".to_string(),
                        titlebar_popup_menu_foreground(),
                        Box::new(
                            move |list: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                                list.menu_open = None;
                                list.send(
                                    json!({
                                        "type": "watchSessionLink",
                                        "sessionId": sidebar_id,
                                        "key": key,
                                        "watched": !watched,
                                    }),
                                    cx,
                                );
                                cx.notify();
                            },
                        ),
                    )
                }
                PullRequestMenuItem::Ready => (
                    None,
                    "Ready for review".to_string(),
                    titlebar_popup_menu_foreground(),
                    Box::new(
                        move |list: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                            list.run_pull_request_action(&key, "ready", cx);
                        },
                    ),
                ),
                PullRequestMenuItem::Merge | PullRequestMenuItem::Close => {
                    let (action, label, confirm) = if item == PullRequestMenuItem::Merge {
                        ("merge", "Merge", "Click again to merge")
                    } else {
                        ("close", "Close PR", "Click again to close")
                    };
                    let armed_key = format!("{action}:{}", link.key);
                    let armed = self.armed.as_deref() == Some(armed_key.as_str());
                    (
                        None,
                        if armed { confirm } else { label }.to_string(),
                        if armed {
                            red
                        } else {
                            titlebar_popup_menu_foreground()
                        },
                        Box::new(
                            move |list: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                                if list.arm_or_confirm(armed_key.clone(), cx) {
                                    list.run_pull_request_action(&key, action, cx);
                                }
                            },
                        ),
                    )
                }
            };
            let id = format!("session-link-menu-{:?}-{}", item, link.key);
            menu = menu.child(
                h_flex()
                    .id(gpui::SharedString::from(id))
                    .h(px(MENU_ITEM_HEIGHT))
                    .flex_shrink_0()
                    .gap(px(8.0))
                    .px(px(8.0))
                    .items_center()
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .hover(|row| row.bg(titlebar_popup_menu_hover_color()))
                    .text_size(px(12.0))
                    .text_color(ink)
                    .whitespace_nowrap()
                    .child(
                        div()
                            .w(px(12.0))
                            .flex_shrink_0()
                            .children(icon.map(|icon| titlebar_svg_icon(icon, 12.0, ink))),
                    )
                    .child(label)
                    .on_click(cx.listener(move |list, _, window, cx| {
                        cx.stop_propagation();
                        on_click(list, window, cx);
                    })),
            );
        }
        h_flex()
            .w_full()
            .flex_shrink_0()
            .justify_end()
            .pr(px(6.0))
            .child(menu)
            .into_any_element()
    }

    /// Every entry's row (a linked link, a suggestion, a removed link): icon, number, title and
    /// state, then its second line when it has one, with its own action on the right.
    fn render_entry(
        &self,
        link: &SessionLink,
        action: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (glyph, tone) = link.glyph();
        let tone_color = session_link_tone_color(tone);
        let red = session_link_tone_color(SessionLinkTone::Closed);
        let open = open_session_link_command(link, &self.key.to_sidebar_session_id());
        let loading = link.loading && link.title.is_none();
        // A PR, issue or ticket's title, label and second line are the forge's text (a title or
        // a failing check can hold a host, a path or a key): masked while drawn, like their hover
        // card; opening and copying the link use the real one (CDXC:ScreenshotMode).
        let title = if loading {
            "Loading…".to_string()
        } else {
            crate::app::screenshot_mode::masked_string(link.title.clone().unwrap_or_default())
        };
        let detail = crate::app::screenshot_mode::masked_string(link.detail_line());
        let failing = link.detail_is_bad();
        let watched = link.watched;
        let watch_line = link.watch_line(watch_clock_ms());
        let row_key = link.key.clone();
        let card_text = link.hover_card_text();
        let row_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let row_bounds_writer = row_bounds.clone();
        h_flex()
            .id(gpui::SharedString::from(format!(
                "session-link-{}",
                link.key
            )))
            .on_prepaint(move |bounds, _, _| row_bounds_writer.set(bounds))
            .link_menu(link.url.clone())
            .tooltip_show_delay(self.tooltip_delay)
            // The row's card, under the buttons' and the icon's own tooltips, which win where the
            // pointer is on them.
            .tooltip(move |window, cx| {
                // The sidebar's session card, spanning the row: the same bubble, look and fonts.
                let row = row_bounds.get();
                let span = SidebarTooltipSpan {
                    left: f32::from(row.left()),
                    right: f32::from(row.right()),
                };
                let card = sidebar_tooltip(card_text.clone(), span, 1.0, window, cx);
                if window.tooltip_presenter_active() {
                    // Drawn in the tooltip host window, right under the row.
                    crate::app::window::frosted_host::anchor_tooltip_below(card.entity_id(), row);
                    card
                } else {
                    // Drawn in this window at the pointer (Linux): opened beyond the row's edge.
                    let (top_gap, bottom_gap) = row_card_gaps(row, &card_text, window);
                    tooltip_with_gap(card, top_gap, bottom_gap, cx)
                }
            })
            .on_hover(cx.listener(move |list, hovered: &bool, _, cx| {
                if *hovered {
                    list.hovered = Some(row_key.clone());
                } else if list.hovered.as_deref() == Some(row_key.as_str()) {
                    list.hovered = None;
                }
                // Moving off a row lets go of its armed ×.
                if list.armed_lets_go() {
                    list.armed = None;
                }
                cx.notify();
            }))
            .h(px(entry_height(link)))
            .w_full()
            .flex_shrink_0()
            .items_start()
            .gap(px(8.0))
            .px(px(8.0))
            .pt(px(ROW_TOP_PADDING))
            .rounded(px(6.0))
            .when(link.finished, |row| row.opacity(0.62))
            .hover(|row| row.bg(titlebar_popup_menu_hover_color()))
            // The state is the icon's colour; hovering the icon says it (gx-core `state_tooltip`).
            .child({
                let tooltip = link.state_tooltip();
                div()
                    .id(gpui::SharedString::from(format!(
                        "session-link-state-{}",
                        link.key
                    )))
                    .pt(px(2.0))
                    .child(titlebar_svg_icon(
                        session_link_glyph_icon(glyph),
                        14.0,
                        tone_color,
                    ))
                    .when(!tooltip.is_empty(), |icon| {
                        icon.tooltip(move |window, cx| {
                            sidebar_style_tooltip(tooltip.clone(), window, cx)
                        })
                    })
            })
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        h_flex()
                            .min_w_0()
                            .gap(px(6.0))
                            .text_size(px(12.5))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(chrome_ink().opacity(0.96))
                                    .child(crate::app::screenshot_mode::masked_string(
                                        link.label.clone(),
                                    )),
                            )
                            // A watched PR (Q5912): a small eye after its number.
                            .when(watched, |line| {
                                line.child(
                                    div()
                                        .id(gpui::SharedString::from(format!(
                                            "session-link-watched-{}",
                                            link.key
                                        )))
                                        .flex_shrink_0()
                                        .pt(px(2.0))
                                        .child(titlebar_svg_icon(
                                            "titlebar/eye-filled.svg",
                                            11.0,
                                            chrome_ink().opacity(0.55).into(),
                                        ))
                                        .tooltip(|window, cx| {
                                            sidebar_style_tooltip(
                                                "Watched: its changes message the agent"
                                                    .to_string(),
                                                window,
                                                cx,
                                            )
                                        }),
                                )
                            })
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_color(chrome_ink().opacity(if loading {
                                        0.45
                                    } else {
                                        0.86
                                    }))
                                    .child(title),
                            ),
                    )
                    .when(!detail.is_empty(), |lines| {
                        lines.child(
                            div()
                                .truncate()
                                .text_size(px(11.5))
                                .text_color(if failing {
                                    red
                                } else {
                                    chrome_ink().opacity(0.55).into()
                                })
                                .child(detail),
                        )
                    })
                    // Issue #1736: whether Watch checks it and when the agent last heard, why
                    // checking fails, or which other session watches it.
                    .when_some(watch_line, |lines, (text, bad)| {
                        // No eye of its own: the watched eye already follows the number.
                        lines.child(
                            div()
                                .map(|line| {
                                    if bad {
                                        line.line_clamp(2).text_ellipsis()
                                    } else {
                                        line.truncate()
                                    }
                                })
                                .text_size(px(11.0))
                                .line_height(px(WATCH_LINE_HEIGHT))
                                .text_color(if bad {
                                    red
                                } else {
                                    chrome_ink().opacity(0.5).into()
                                })
                                .child(text),
                        )
                    }),
            )
            .child(action)
            .when_some(open, |row, open| {
                row.cursor_pointer()
                    .on_click(cx.listener(move |list, _, window, cx| {
                        list.send(open.clone(), cx);
                        list.close(window, cx);
                    }))
            })
            .into_any_element()
    }

    /// A linked entry's ×: a first click arms it, turning the × a soft red, a second removes the
    /// link.
    ///
    /// CDXC:SessionLinks 2026-11-04 DECISION:
    /// User: "when i click on the x button for links please don't show 'Remove?' instead make the x button turn redish to indicate i need to click again to confirm pls". The armed × keeps its size and place and turns red on a faint red fill; it lets go after three seconds or when the pointer leaves its row. This replaces the red "Remove?" word of the 2026-10-24 decision above.
    fn render_remove_button(&self, link: &SessionLink, cx: &mut Context<Self>) -> AnyElement {
        let red = session_link_tone_color(SessionLinkTone::Closed);
        let armed = self.armed.as_deref() == Some(link.key.as_str());
        let key = link.key.clone();
        h_flex()
            .id(gpui::SharedString::from(format!(
                "session-link-remove-{}",
                link.key
            )))
            .flex_shrink_0()
            .h(px(BUTTON_HEIGHT))
            .px(px(4.0))
            .items_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(if armed {
                "Click again to remove the link"
            } else {
                "Remove from this session"
            })
            .when(armed, |button| button.bg(red.opacity(0.16)))
            .when(!armed, |button| {
                button.hover(|button| {
                    button.bg(chrome_ink()
                        .opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
                })
            })
            .child(titlebar_svg_icon(
                "titlebar/x.svg",
                12.0,
                if armed {
                    red
                } else {
                    chrome_ink().opacity(0.6).into()
                },
            ))
            .tooltip(move |window, cx| {
                sidebar_style_tooltip(
                    if armed {
                        "Click again to remove the link"
                    } else {
                        "Remove from this session"
                    }
                    .to_string(),
                    window,
                    cx,
                )
            })
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.click_remove(key.clone(), cx);
            }))
            .into_any_element()
    }

    /// A suggestion's Link or a removed link's Restore: a small icon button where a linked entry's
    /// × sits, named by its tooltip.
    ///
    /// CDXC:SessionLinks 2026-10-24 DECISION:
    /// User: "for suggested i want the row to look just like the regular rows we have there". Suggested and Removed rows are drawn like linked ones; only their action differs, an icon button (link "Link", arrow-back "Restore") instead of a bordered text button.
    fn icon_button(
        id: String,
        icon: &'static str,
        tooltip: &'static str,
        on_click: impl Fn(&mut Self, &gpui::ClickEvent, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_flex()
            .id(gpui::SharedString::from(id))
            .flex_shrink_0()
            .h(px(BUTTON_HEIGHT))
            .px(px(4.0))
            .items_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .hover(|button| {
                button
                    .bg(chrome_ink()
                        .opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
            })
            .role(gpui::Role::Button)
            .aria_label(tooltip)
            .child(titlebar_svg_icon(
                icon,
                13.0,
                chrome_ink().opacity(0.7).into(),
            ))
            .tooltip(move |window, cx| sidebar_style_tooltip(tooltip.to_string(), window, cx))
            .on_click(cx.listener(move |list, event, window, cx| {
                cx.stop_propagation();
                on_click(list, event, window, cx);
            }))
            .into_any_element()
    }

    fn restore(&mut self, key: String, cx: &mut Context<Self>) {
        self.removing.retain(|pending| pending != &key);
        let sidebar_id = self.key.to_sidebar_session_id();
        self.send(
            json!({ "type": "restoreSessionLink", "sessionId": sidebar_id, "key": key }),
            cx,
        );
        cx.notify();
    }

    /// The collapsed "Removed (N)" group: its header toggles it, each row offers Restore.
    fn render_removed(&self, links: &SessionLinks, cx: &mut Context<Self>) -> Option<AnyElement> {
        let removed: Vec<&ghostex_gx_core::SuggestedSessionLink> = links.removed.iter().collect();
        if removed.is_empty() {
            return None;
        }
        let open = !self.is_folded("removed");
        let mut group = v_flex().w_full().gap(px(2.0)).child(self.section_header(
            "removed",
            "Removed",
            removed.len(),
            cx,
        ));
        if open {
            for link in removed {
                let key = link.key.clone();
                let restore = Self::icon_button(
                    format!("session-link-restore-{}", link.key),
                    "titlebar/arrow-back-up.svg",
                    "Restore",
                    move |list, _, _, cx| list.restore(key.clone(), cx),
                    cx,
                );
                group = group.child(self.render_entry(&link.as_link(), restore, cx));
            }
        }
        Some(group.into_any_element())
    }

    /// The list's height for what it shows now, capped by `max_height`.
    pub(crate) fn fitted_height(&self) -> f32 {
        let shown = self.shown_links();
        // An open ⋯ menu is drawn in the list under its row, so the list grows by it.
        let menu = self
            .menu_open
            .as_deref()
            .and_then(|key| shown.as_ref()?.items.iter().find(|link| link.key == key))
            .filter(|link| {
                SESSION_LINK_GROUPS
                    .iter()
                    .any(|(group, _)| link_in_group(link, group) && !self.is_folded(group))
            })
            .map_or(0.0, |link| pull_request_menu_height(link) + 2.0);
        (session_links_list_height_showing(
            shown.as_ref(),
            &self.merged,
            &self.shown_folded(),
            self.all_suggested,
        ) + menu)
            .min(self.max_height)
            .max(80.0)
    }

    /// The list as drawn: gxserver's, with the links removed here already under Removed.
    fn shown_links(&self) -> Option<SessionLinks> {
        let links = self.links.as_ref()?;
        Some(if self.removing.is_empty() {
            links.clone()
        } else {
            links.without_removed(&self.removing)
        })
    }

    fn is_folded(&self, section: &str) -> bool {
        match (section, self.suggested_open) {
            ("suggested", Some(open)) => !open,
            _ => self.folded.iter().any(|folded| folded == section),
        }
    }

    /// The groups drawn folded: the saved folds, with this open's Suggested over them.
    fn shown_folded(&self) -> Vec<String> {
        let mut folded = self.folded.clone();
        if let Some(open) = self.suggested_open {
            folded.retain(|group| group != "suggested");
            if !open {
                folded.push("suggested".to_string());
            }
        }
        folded
    }

    fn toggle_section(&mut self, section: &'static str, cx: &mut Context<Self>) {
        let fold = !self.is_folded(section);
        if section == "suggested" {
            self.suggested_open = Some(!fold);
        }
        if fold {
            self.folded.push(section.to_string());
        } else {
            self.folded.retain(|folded| folded != section);
            // The last sections sit at the bottom of a list the window does not grow for, so
            // opening one scrolls its rows into view.
            if matches!(section, "suggested" | "removed") {
                self.scroll.scroll_to_bottom();
            }
        }
        self.send(
            json!({ "type": "setSessionLinksFolded", "section": section, "folded": fold }),
            cx,
        );
        cx.notify();
    }

    /// A section's header: the chevron, its title and its count, folding the section on a click.
    fn section_header(
        &self,
        section: &'static str,
        title: &str,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let folded = self.is_folded(section);
        // Clearable section headers (Open, Loading, Merged / Closed, Suggested) carry a × that
        // removes every link in the section, shown while the pointer is on the header or the ×
        // waits for its second click.
        let clear = section_header_key(section).map(|header_key| {
            let armed = self.armed.as_deref() == Some(header_key);
            let hovered = self.hovered.as_deref() == Some(header_key);
            (
                header_key,
                (hovered || armed).then(|| self.render_remove_all_button(section, armed, cx)),
            )
        });
        h_flex()
            .id(gpui::SharedString::from(format!(
                "session-links-section-{section}"
            )))
            .h(px(SECTION_HEIGHT))
            .px(px(8.0))
            .items_end()
            .pb(px(4.0))
            .text_size(px(11.0))
            .text_color(chrome_ink().opacity(0.55))
            .cursor_pointer()
            .hover(|header| header.text_color(chrome_ink().opacity(0.85)))
            .role(gpui::Role::Button)
            .aria_label(format!("{title} {count}"))
            // The chevron centres on the text's own line: aligned to the bottom of the header it
            // sat on the line box's bottom, below the letters.
            .child(
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .line_height(px(14.0))
                    .child(titlebar_svg_icon(
                        if folded {
                            "titlebar/chevron-right.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        },
                        11.0,
                        chrome_ink().opacity(0.55).into(),
                    ))
                    .child(title.to_string())
                    .child(count.to_string()),
            )
            .when_some(clear, |header, (header_key, button)| {
                header
                    .on_hover(cx.listener(move |list, hovered: &bool, _, cx| {
                        if *hovered {
                            list.hovered = Some(header_key.to_string());
                        } else if list.hovered.as_deref() == Some(header_key) {
                            list.hovered = None;
                        }
                        // Moving off the header lets go of its armed ×.
                        if list.armed_lets_go() {
                            list.armed = None;
                        }
                        cx.notify();
                    }))
                    .child(div().flex_1())
                    .children(button)
            })
            .on_click(cx.listener(move |list, _, _, cx| list.toggle_section(section, cx)))
            .into_any_element()
    }

    /// A section header's ×: the same look as a row's, which turns soft red once armed.
    fn render_remove_all_button(
        &self,
        section: &'static str,
        armed: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let red = session_link_tone_color(SessionLinkTone::Closed);
        let label = if armed {
            "Click again to remove all"
        } else {
            "Remove all"
        };
        h_flex()
            .id(gpui::SharedString::from(format!(
                "session-links-{section}-remove-all"
            )))
            .flex_shrink_0()
            .h(px(BUTTON_HEIGHT))
            .px(px(4.0))
            .items_center()
            .rounded(px(5.0))
            .cursor_pointer()
            .role(gpui::Role::Button)
            .aria_label(label)
            .when(armed, |button| button.bg(red.opacity(0.16)))
            .when(!armed, |button| {
                button.hover(|button| {
                    button.bg(chrome_ink()
                        .opacity(crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
                })
            })
            .child(titlebar_svg_icon(
                "titlebar/x.svg",
                12.0,
                if armed {
                    red
                } else {
                    chrome_ink().opacity(0.6).into()
                },
            ))
            .tooltip(move |window, cx| {
                sidebar_style_tooltip(
                    if armed { "Remove all?" } else { "Remove all" }.to_string(),
                    window,
                    cx,
                )
            })
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.click_remove_all_in_section(section, cx);
            }))
            .into_any_element()
    }

    /// The row under the first suggestions: "Show all N" shows the rest in place, "Show fewer"
    /// folds them again (CDXC:SessionLinks 2026-10-27 on `SUGGESTED_SHOWN_FIRST`). Drawn like a
    /// section header, which is the list's other line that only shows or hides rows.
    fn render_show_all_suggested(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let label = if self.all_suggested {
            "Show fewer".to_string()
        } else {
            format!("Show all {count}")
        };
        h_flex()
            .id("session-links-suggested-show-all")
            .h(px(SECTION_HEIGHT))
            .px(px(8.0))
            .items_center()
            .text_size(px(11.0))
            .text_color(chrome_ink().opacity(0.55))
            .cursor_pointer()
            .hover(|row| row.text_color(chrome_ink().opacity(0.85)))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .child(label)
            .on_click(cx.listener(|list, _, _, cx| {
                list.all_suggested = !list.all_suggested;
                cx.notify();
            }))
            .into_any_element()
    }

    /// Collapsible "Merged worktrees N" section header, with neutral Clean up and Keep buttons on
    /// the right (Q5672 Option B).
    fn render_merged_worktrees_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let folded = self.is_folded("mergedWorktrees");
        let count = self.merged.count();
        let coordinator_id = self.key.to_sidebar_session_id();
        let clean_up_tip = if count == 1 {
            "Remove the worktree of this thread and put it to sleep. A worktree with uncommitted changes is kept."
                .to_string()
        } else {
            format!(
                "Remove the worktrees of these {count} threads and put them to sleep. A worktree with uncommitted changes is kept."
            )
        };
        let keep_tip =
            "Keep these threads and their worktrees. Ghostex won't ask again for these PRs."
                .to_string();
        let clean_up_cmd = json!({
            "type": "answerWorkCleanupThreads",
            "sessionId": coordinator_id,
            "answer": "cleanUp",
        });
        let keep_cmd = json!({
            "type": "answerWorkCleanupThreads",
            "sessionId": coordinator_id,
            "answer": "keep",
        });
        h_flex()
            .id("session-links-section-mergedWorktrees")
            .h(px(SECTION_HEIGHT))
            .px(px(8.0))
            .items_center()
            .gap(px(6.0))
            .text_size(px(11.0))
            .text_color(chrome_ink().opacity(0.55))
            .cursor_pointer()
            .hover(|header| header.text_color(chrome_ink().opacity(0.85)))
            .role(gpui::Role::Button)
            .aria_label(if count > 0 {
                format!("Merged worktrees {count}")
            } else {
                "Merged worktrees".to_string()
            })
            .child(
                h_flex()
                    .gap(px(5.0))
                    .items_center()
                    .min_w_0()
                    .line_height(px(14.0))
                    .child(titlebar_svg_icon(
                        if folded {
                            "titlebar/chevron-right.svg"
                        } else {
                            "titlebar/chevron-down.svg"
                        },
                        11.0,
                        chrome_ink().opacity(0.55).into(),
                    ))
                    .child(ghostex_i18n::tr("Merged worktrees"))
                    .when(count > 0, |left| left.child(count.to_string())),
            )
            .child(div().flex_1())
            .when(count > 0, |header| {
                header.child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            h_flex()
                                .id("session-links-merged-cleanup-all")
                                .flex_shrink_0()
                                .h(px(BUTTON_HEIGHT))
                                .px(px(6.0))
                                .items_center()
                                .rounded(px(5.0))
                                .border_1()
                                .border_color(chrome_ink().opacity(0.11))
                                .bg(chrome_ink().opacity(0.08))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(chrome_ink().opacity(0.82))
                                .cursor_pointer()
                                .hover(|btn| {
                                    btn.bg(chrome_ink().opacity(0.14))
                                        .text_color(chrome_ink().opacity(0.96))
                                })
                                .role(gpui::Role::Button)
                                .aria_label("Clean up")
                                .tooltip(move |window, cx| {
                                    sidebar_style_tooltip(clean_up_tip.clone(), window, cx)
                                })
                                .on_click(cx.listener(move |list, _, _, cx| {
                                    cx.stop_propagation();
                                    list.send(clean_up_cmd.clone(), cx);
                                }))
                                .child(ghostex_i18n::tr("Clean up")),
                        )
                        .child(
                            h_flex()
                                .id("session-links-merged-keep-all")
                                .flex_shrink_0()
                                .h(px(BUTTON_HEIGHT))
                                .px(px(5.0))
                                .items_center()
                                .rounded(px(5.0))
                                .text_size(px(11.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(chrome_ink().opacity(0.55))
                                .cursor_pointer()
                                .hover(|btn| {
                                    btn.bg(chrome_ink().opacity(0.08))
                                        .text_color(chrome_ink().opacity(0.88))
                                })
                                .role(gpui::Role::Button)
                                .aria_label("Keep")
                                .tooltip(move |window, cx| {
                                    sidebar_style_tooltip(keep_tip.clone(), window, cx)
                                })
                                .on_click(cx.listener(move |list, _, _, cx| {
                                    cx.stop_propagation();
                                    list.send(keep_cmd.clone(), cx);
                                }))
                                .child(ghostex_i18n::tr("Keep")),
                        ),
                )
            })
            .on_click(cx.listener(|list, _, _, cx| list.toggle_section("mergedWorktrees", cx)))
            .into_any_element()
    }

    /// One merged worktree row: neutral merge icon, branch name, "#PR merged · Safe to remove" or
    /// "#PR merged · Kept: <reason>", and per-worktree Clean up / Keep icon buttons on hover.
    fn render_merged_worktree_row(
        &self,
        worktree: &CoordinatorMergedWorktree,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row_key = format!("worktree:{}", worktree.sidebar_session_id);
        let hovered = self.hovered.as_deref() == Some(row_key.as_str());
        let hover_key = row_key.clone();
        let detail = worktree.detail_line();
        let clean_up_id = worktree.sidebar_session_id.clone();
        let keep_id = worktree.sidebar_session_id.clone();
        let clean_up_button = h_flex()
            .id(gpui::SharedString::from(format!(
                "session-links-worktree-cleanup-{}",
                worktree.sidebar_session_id
            )))
            .flex_shrink_0()
            .w(px(BUTTON_HEIGHT))
            .h(px(BUTTON_HEIGHT))
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .bg(chrome_ink().opacity(0.08))
            .cursor_pointer()
            .hover(|btn| {
                btn.bg(chrome_ink()
                    .opacity(0.08 + crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
            })
            .role(gpui::Role::Button)
            .aria_label(format!("Clean up {}", worktree.branch))
            .child(titlebar_svg_icon(
                "titlebar/archive.svg",
                12.0,
                chrome_ink().opacity(0.78).into(),
            ))
            .tooltip(|window, cx| {
                sidebar_style_tooltip(
                    "Remove this worktree and put the thread to sleep.".to_string(),
                    window,
                    cx,
                )
            })
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.send(
                    json!({
                        "type": "answerWorkCleanup",
                        "sessionId": clean_up_id,
                        "answer": "cleanUp",
                    }),
                    cx,
                );
            }));
        let keep_button = h_flex()
            .id(gpui::SharedString::from(format!(
                "session-links-worktree-keep-{}",
                worktree.sidebar_session_id
            )))
            .flex_shrink_0()
            .w(px(BUTTON_HEIGHT))
            .h(px(BUTTON_HEIGHT))
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .bg(chrome_ink().opacity(0.08))
            .cursor_pointer()
            .hover(|btn| {
                btn.bg(chrome_ink()
                    .opacity(0.08 + crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA))
            })
            .role(gpui::Role::Button)
            .aria_label(format!("Keep {}", worktree.branch))
            .child(titlebar_svg_icon(
                "titlebar/x.svg",
                12.0,
                chrome_ink().opacity(0.6).into(),
            ))
            .tooltip(|window, cx| {
                sidebar_style_tooltip(
                    "Keep this thread and its worktree. Ghostex won't ask again for this PR."
                        .to_string(),
                    window,
                    cx,
                )
            })
            .on_click(cx.listener(move |list, _, _, cx| {
                cx.stop_propagation();
                list.send(
                    json!({
                        "type": "answerWorkCleanup",
                        "sessionId": keep_id,
                        "answer": "keep",
                    }),
                    cx,
                );
            }));
        let kept_detail = worktree.kept_detail.clone();
        let row_bounds = Rc::new(Cell::new(Bounds::<Pixels>::default()));
        let row_bounds_writer = row_bounds.clone();
        h_flex()
            .id(gpui::SharedString::from(format!(
                "session-links-worktree-{}",
                worktree.sidebar_session_id
            )))
            .on_prepaint(move |bounds, _, _| row_bounds_writer.set(bounds))
            .h(px(ROW_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .items_start()
            .gap(px(8.0))
            .px(px(8.0))
            .pt(px(ROW_TOP_PADDING))
            .rounded(px(6.0))
            .hover(|row| row.bg(titlebar_popup_menu_hover_color()))
            .on_hover(cx.listener(move |list, is_hovered: &bool, _, cx| {
                if *is_hovered {
                    list.hovered = Some(hover_key.clone());
                } else if list.hovered.as_deref() == Some(hover_key.as_str()) {
                    list.hovered = None;
                }
                if list.armed_lets_go() {
                    list.armed = None;
                }
                cx.notify();
            }))
            .when_some(kept_detail, |row, tip| {
                row.tooltip_show_delay(self.tooltip_delay)
                    .tooltip(move |window, cx| {
                        let row = row_bounds.get();
                        let card = sidebar_style_tooltip(tip.clone(), window, cx);
                        if window.tooltip_presenter_active() {
                            crate::app::window::frosted_host::anchor_tooltip_below(
                                card.entity_id(),
                                row,
                            );
                            card
                        } else {
                            let (top_gap, bottom_gap) = row_card_gaps(row, &tip, window);
                            tooltip_with_gap(card, top_gap, bottom_gap, cx)
                        }
                    })
            })
            .child(div().pt(px(2.0)).flex_shrink_0().child(titlebar_svg_icon(
                "titlebar/git-merge.svg",
                14.0,
                chrome_ink().opacity(0.55).into(),
            )))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.0))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(chrome_ink().opacity(0.92))
                            .child(crate::app::screenshot_mode::masked_string(
                                worktree.branch.clone(),
                            )),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(chrome_ink().opacity(0.55))
                            .child(crate::app::screenshot_mode::masked_string(detail)),
                    ),
            )
            .when(hovered, |row| {
                row.child(
                    h_flex()
                        .flex_shrink_0()
                        .items_center()
                        .gap(px(3.0))
                        .child(clean_up_button)
                        .child(keep_button),
                )
            })
            .into_any_element()
    }

    /// Quiet auto-cleaned summary row shown inside Merged worktrees only when the user enabled
    /// `cleanUpMergedThreads` and gxserver cleaned worktrees up by itself.
    fn render_auto_cleaned_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let count = self.merged.auto_cleaned;
        let can_undo = self.merged.auto_cleaned_undo > 0;
        let coordinator_id = self.key.to_sidebar_session_id();
        let label = if count == 1 {
            "Cleaned up 1 worktree".to_string()
        } else {
            format!("Cleaned up {count} worktrees")
        };
        let undo_cmd = json!({
            "type": "answerWorkCleanupThreads",
            "sessionId": coordinator_id,
            "answer": "undo",
        });
        let dismiss_cmd = json!({
            "type": "answerWorkCleanupThreads",
            "sessionId": coordinator_id,
            "answer": "dismiss",
        });
        h_flex()
            .id("session-links-worktrees-auto-cleaned")
            .h(px(ONE_LINE_ROW_HEIGHT))
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(8.0))
            .px(px(8.0))
            .rounded(px(6.0))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(chrome_ink().opacity(0.55))
                    .child(label),
            )
            .when(can_undo, |row| {
                row.child(
                    h_flex()
                        .id("session-links-worktrees-undo")
                        .flex_shrink_0()
                        .h(px(BUTTON_HEIGHT))
                        .px(px(6.0))
                        .items_center()
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(chrome_ink().opacity(0.11))
                        .bg(chrome_ink().opacity(0.08))
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(chrome_ink().opacity(0.82))
                        .cursor_pointer()
                        .hover(|btn| {
                            btn.bg(chrome_ink().opacity(
                                0.08 + crate::app::window::native_modal_kit::UI_HOVER_WASH_ALPHA,
                            ))
                        })
                        .role(gpui::Role::Button)
                        .aria_label("Undo")
                        .tooltip(|window, cx| {
                            sidebar_style_tooltip(
                                "Put the worktrees back on their branches and keep them."
                                    .to_string(),
                                window,
                                cx,
                            )
                        })
                        .on_click(cx.listener(move |list, _, _, cx| {
                            cx.stop_propagation();
                            list.send(undo_cmd.clone(), cx);
                        }))
                        .child(ghostex_i18n::tr("Undo")),
                )
            })
            .child(Self::icon_button(
                "session-links-worktrees-dismiss".to_string(),
                "titlebar/x.svg",
                "Hide this line",
                move |list, _, _, cx| list.send(dismiss_cmd.clone(), cx),
                cx,
            ))
            .into_any_element()
    }

    /// A link the chat only mentioned: its row with Link, which adds it to the session.
    fn render_suggestion(
        &self,
        suggestion: &ghostex_gx_core::SuggestedSessionLink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // A Linear ticket not read yet has no URL; its ID links it as well.
        let link = suggestion
            .url
            .clone()
            .unwrap_or_else(|| suggestion.label.clone());
        let sidebar_id = self.key.to_sidebar_session_id();
        let add = Self::icon_button(
            format!("session-link-add-{}", suggestion.key),
            "titlebar/link.svg",
            "Link",
            move |list, _, _, cx| {
                list.send(
                    json!({
                        "type": "addSessionLink",
                        "sessionId": sidebar_id,
                        "link": link,
                    }),
                    cx,
                );
            },
            cx,
        );
        // Its × (on hover, twice to confirm, like a linked row's) dismisses it for good: it goes
        // under Removed (CDXC:SessionLinks 2026-10-27 on `dismiss_suggestion` in
        // server/src/session_links/store.rs).
        let link = suggestion.as_link();
        let hovered = self.hovered.as_deref() == Some(link.key.as_str());
        let armed = self.armed.as_deref() == Some(link.key.as_str());
        let actions = h_flex()
            .flex_shrink_0()
            .gap(px(2.0))
            .child(add)
            .when(hovered || armed, |actions| {
                actions.child(self.render_remove_button(&link, cx))
            })
            .into_any_element();
        self.render_entry(&link, actions, cx)
    }
}

impl Render for SessionLinksList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The card and the dropdown are windows of their own that follow what the list shows; the
        // web page sizes its card from `fitted_height` as it draws.
        #[cfg(not(ghostex_web))]
        {
            // Drawn inside the main window, its hover cards draw there and it takes its height
            // there; it never resizes this window, the main window (titlebar/in_window_popup.rs).
            let in_main_window =
                crate::app::titlebar::in_window_popup::drawn_in_main_window(window);
            // Its rows' hover cards are often taller than this window, so they draw in the tooltip
            // host window rather than inside it (window/frosted_host.rs).
            if !in_main_window {
                crate::app::window::frosted_host::host_window_tooltips_always(window, cx);
            }
            let fitted = self.fitted_height();
            if self.fitted_height != Some(fitted) {
                self.fitted_height = Some(fitted);
                // The dropdown hangs above the Links pill, so it keeps its bottom edge and its
                // top moves (`fit_session_links_popup`); the card beside the sidebar hangs from
                // its row and keeps its top, which is what `Window::resize` does.
                //
                // CDXC:SessionLinks 2026-11-11 WHY: The app entity is never updated from a draw.
                // The first draw of the dropdown happens while the app is still opening it, and
                // updating the app then quit it ("cannot update GhostexGpuiApp while it is
                // already being updated"). The refit runs once the current update is over, from
                // the app's own deferred queue and not `Window::defer`: that keeps this window
                // leased while it runs, and the refit has to move this very window. A list that
                // already has its window's height moves nothing.
                let main_app = self.main_app.clone();
                let handle = window.window_handle();
                let dropdown = self.host == SessionLinksListHost::Dropdown;
                cx.defer(move |cx| {
                    let anchored = dropdown
                        && main_app
                            .update(cx, |app, cx| app.fit_session_links_popup(fitted, cx))
                            .unwrap_or(false);
                    if !anchored && !in_main_window {
                        let _ = handle.update(cx, |_, window, _| {
                            window.resize(gpui::size(window.bounds().size.width, px(fitted)))
                        });
                    }
                });
            }
        }
        #[cfg(ghostex_web)]
        let _ = window;
        let links = self.shown_links().unwrap_or_default();
        // CDXC:SessionLinks 2026-11-08 WHY: The count is what Open and Pinned list as not finished, so it agrees with them. Counting only links with a state said "0 open" over "Open 1" for a Linear ticket Ghostex cannot read (no Linear key for its workspace), which is never loading and never gets a state; one still loading waits under Loading and is not counted.
        let open = links
            .items
            .iter()
            .filter(|item| !item.finished && !item.loading)
            .count();
        let failing = links
            .items
            .iter()
            .filter(|item| item.checks.as_deref() == Some("failing"))
            .count();
        let merged_count = self.merged.count();
        let summary = [
            Some(format!("{open} open")),
            (failing > 0)
                .then(|| ghostex_gx_protocol::plural(failing, "failing check", "failing checks")),
            (merged_count > 0).then(|| format!("{merged_count} merged")),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let mut body = v_flex().w_full().gap(px(2.0));
        for (section, title) in SESSION_LINK_GROUPS {
            if section == "finished" && !self.merged.is_empty() {
                body = body.child(self.render_merged_worktrees_header(cx));
                if !self.is_folded("mergedWorktrees") {
                    for worktree in &self.merged.items {
                        body = body.child(self.render_merged_worktree_row(worktree, cx));
                    }
                    if self.merged.auto_cleaned > 0 {
                        body = body.child(self.render_auto_cleaned_row(cx));
                    }
                }
            }
            let items: Vec<&SessionLink> = links
                .items
                .iter()
                .filter(|item| link_in_group(item, section))
                .collect();
            if items.is_empty() {
                continue;
            }
            body = body.child(self.section_header(section, title, items.len(), cx));
            if !self.is_folded(section) {
                for item in items {
                    body = body.child(self.render_row(item, cx));
                    if self.menu_open.as_deref() == Some(item.key.as_str()) {
                        body = body.child(self.render_pull_request_menu(item, cx));
                    }
                }
            }
        }
        if !links.suggested.is_empty() {
            body = body.child(self.section_header(
                "suggested",
                "Suggested",
                links.suggested.len(),
                cx,
            ));
            if !self.is_folded("suggested") {
                let shown = suggestions_shown(links.suggested.len(), self.all_suggested);
                for suggestion in &links.suggested[..shown] {
                    body = body.child(self.render_suggestion(suggestion, cx));
                }
                if links.suggested.len() > SUGGESTED_SHOWN_FIRST {
                    body = body.child(self.render_show_all_suggested(links.suggested.len(), cx));
                }
            }
        }
        if let Some(removed) = self.render_removed(&links, cx) {
            body = body.child(removed);
        }
        if links.items.is_empty() && links.suggested.is_empty() && self.merged.is_empty() {
            body = body.child(
                div()
                    .p(px(12.0))
                    .text_size(px(12.0))
                    .text_color(chrome_ink().opacity(0.55))
                    .child(ghostex_i18n::tr("This session has no links.")),
            );
        }
        // + opens the "Add a link" dialog, which takes the keyboard (this popup never does), and
        // closes the list (CDXC:SessionLinks 2026-10-27 in window/add_session_link_modal.rs).
        let add_link = Self::icon_button(
            "session-links-add".to_string(),
            "titlebar/plus.svg",
            "Add a link",
            |list, _, window, cx| {
                let key = list.key.clone();
                let _ = list.main_app.update(cx, |app, cx| {
                    app.open_gpui_add_session_link_modal(&key, cx);
                });
                list.close(window, cx);
            },
            cx,
        );
        let card = self.host == SessionLinksListHost::Card;
        div()
            .id("session-links-list")
            .role(gpui::Role::Dialog)
            .aria_label("Links")
            .relative()
            .size_full()
            .overflow_hidden()
            .rounded(px(8.0))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            // CDXC:SessionLinks 2026-11-06 DECISION:
            // User, of the Links panel a hovered session row opens: "this panel for links is too dark man, please fix it to be like the other panels in the sidebar like the hamburger menu one for example". The card and the dropdown both take the sidebar menus' surface (`popup_menu_surface`), hairline, row hover and header rule; the card's own chrome-coloured fill (the sidebar's raw base, near-black on a dark theme) is gone.
            .bg(popup_menu_surface())
            .children(crate::app::helpers::popup_window_backdrop(
                gpui::Corners::all(px(8.0)),
                popup_menu_surface(),
                crate::app::helpers::chrome_uses_light_appearance(),
            ))
            .text_color(chrome_ink())
            // The card stays while the pointer is on it and closes once it leaves both the card
            // and its row (window/session_links_card.rs).
            .when(card, |list| {
                list.on_hover(cx.listener(|list, hovered: &bool, _, cx| {
                    let hovered = *hovered;
                    let _ = list.main_app.update(cx, |app, cx| {
                        app.set_session_links_card_hovered(hovered, cx);
                    });
                }))
            })
            .child(
                v_flex()
                    .size_full()
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .h(px(HEADER_HEIGHT))
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(8.0))
                            .pl(px(12.0))
                            .border_b_1()
                            .border_color(titlebar_popup_menu_border_color())
                            .text_size(px(13.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(chrome_ink().opacity(0.96))
                            .child(ghostex_i18n::tr("Links"))
                            .child(
                                div()
                                    .font_weight(FontWeight::NORMAL)
                                    .text_size(px(12.0))
                                    .text_color(chrome_ink().opacity(0.55))
                                    .child(summary),
                            )
                            .child(div().flex_1())
                            .child(div().pr(px(8.0)).child(add_link)),
                    )
                    .child(
                        div().relative().w_full().min_h_0().flex_1().child(
                            v_flex()
                                .id("session-links-scroll")
                                .size_full()
                                .overflow_y_scroll()
                                .track_scroll(&self.scroll)
                                .p(px(6.0))
                                .child(body),
                        ),
                    ),
            )
    }
}

/// Suggested's fold for a list opening on `links`: unfolded with 2 or fewer linked links (gx-core
/// `SessionLinks::suggested_opens_unfolded`), else the saved fold (`None`).
fn suggested_open_on_open(links: Option<&SessionLinks>) -> Option<bool> {
    links
        .filter(|links| links.suggested_opens_unfolded())
        .map(|_| true)
}

/// The groups folded shut, from `sessionLinksFoldedGroups`; Merged / Closed and Removed start
/// folded.
pub(crate) fn folded_session_link_groups() -> Vec<String> {
    let settings = crate::shared_settings::shared_sidebar_settings_snapshot();
    match settings
        .object()
        .get("sessionLinksFoldedGroups")
        .and_then(serde_json::Value::as_array)
    {
        Some(groups) => groups
            .iter()
            .filter_map(serde_json::Value::as_str)
            .map(str::to_string)
            .collect(),
        None => vec!["finished".to_string(), "removed".to_string()],
    }
}
