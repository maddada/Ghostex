//! The Notifications page's Muted list: the Spaces and projects that tell the user nothing, each
//! with Unmute (server/src/inbox_list/mutes.rs).

use super::super::super::fields::{
    ButtonVariant, Off, RowSpec, Wait, keep_answer, last_answer, setting_row, settings_button,
    settings_section, unseen,
};
use super::super::super::page::PageBlock;
use super::super::super::store::store_gxserver_rpc;
use super::{GeneralCx, GeneralTab};
use ghostex_i18n::tr_args;
use gpui::{AnyElement, Context, IntoElement as _};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(10);

/// How old the list may be when the page is drawn: a mute made in the sidebar or on another device
/// shows the next time.
const FRESH_FOR: Duration = Duration::from_secs(3);

/// What the page last read from `/api/readInbox`.
#[derive(Default)]
pub(super) struct MutedList {
    list: Option<Value>,
    /// `list` is this visit's own answer; until then Unmute waits.
    own_answer: bool,
    /// Since when it waits.
    wait: Wait,
    /// Reading or unmuting failed, in gxserver's words.
    problem: Option<String>,
    asked: Option<Instant>,
    asking: bool,
}

impl MutedList {
    /// How many rows it has isn't known yet, so nothing stands below it that they would push down
    /// (CDXC:Settings 2026-12-29 in fields/steady.rs).
    pub(super) fn unread(&self) -> bool {
        self.asking && self.list.is_none() && self.problem.is_none()
    }
}

fn read(page: &mut GeneralTab, cx: &mut Context<GeneralTab>) {
    page.muted.asking = true;
    if page.muted.asked.is_none() {
        page.muted.wait = Wait::begin(cx);
    }
    page.muted.asked = Some(Instant::now());
    let this = cx.weak_entity();
    store_gxserver_rpc(
        &page.store.clone(),
        "/api/readInbox",
        json!({ "fresh": true }),
        TIMEOUT,
        move |result, cx| {
            let _ = this.update(cx, |page, cx| {
                page.muted.asking = false;
                let changed = match result {
                    Ok(list) => {
                        // Only the muted ones: the page draws no others.
                        let projects: Vec<&Value> = list["projects"]
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter(|project| project["muted"] == true)
                            .collect();
                        let list = json!({
                            "mutedSpaces": list["mutedSpaces"],
                            "projects": projects,
                        });
                        let changed =
                            !page.muted.own_answer || page.muted.list.as_ref() != Some(&list);
                        if !page.muted.own_answer {
                            // It says that reading failed, which it no longer does.
                            page.muted.problem = None;
                            page.muted.own_answer = true;
                        }
                        keep_answer("notifications", None, "muted", list.clone());
                        page.muted.list = Some(list);
                        changed
                    }
                    // What this visit read stays; without anything, the row says why.
                    Err(problem) if !page.muted.own_answer => {
                        page.muted.list = None;
                        page.muted.problem.replace(problem.clone()) != Some(problem)
                    }
                    Err(_) => false,
                };
                if changed {
                    cx.notify();
                }
            });
        },
        cx,
    );
}

fn unmute(page: &mut GeneralTab, params: Value, cx: &mut Context<GeneralTab>) {
    page.muted.problem = None;
    let this = cx.weak_entity();
    store_gxserver_rpc(
        &page.store.clone(),
        "/api/updateInbox",
        params,
        TIMEOUT,
        move |result, cx| {
            let _ = this.update(cx, |page, cx| {
                page.muted.problem = result.err();
                read(page, cx);
                cx.notify();
            });
        },
        cx,
    );
}

fn row(
    g: &GeneralCx,
    id: String,
    name: &str,
    note: String,
    params: Value,
    waiting: Off,
    cx: &mut Context<GeneralTab>,
) -> AnyElement {
    let button = settings_button(
        &g.p,
        gpui::SharedString::from(format!("{id}-unmute")),
        "Unmute",
        None,
        ButtonVariant::Outline,
        waiting,
        None,
        move |page: &mut GeneralTab, _, cx| unmute(page, params.clone(), cx),
        cx,
    );
    let spec = RowSpec::new(name.to_string()).description(note);
    setting_row::<GeneralTab>(&g.p, id, spec, None, button, cx)
}

pub(super) fn muted_section(
    page: &mut GeneralTab,
    g: &GeneralCx,
    cx: &mut Context<GeneralTab>,
) -> Option<PageBlock> {
    // It holds no setting of its own, so `subsection_visible` never counts it.
    if g.search.is_searching() || g.search.is_fold_pass() {
        return None;
    }
    let old = (page.muted.asked).is_none_or(|asked| asked.elapsed() > FRESH_FOR);
    if old && !page.muted.asking {
        read(page, cx);
    }
    if page.muted.list.is_none() && page.muted.problem.is_none() {
        page.muted.list = last_answer("notifications", None, "muted");
    }
    let known = page.muted.list.is_some();
    let muted = &page.muted;
    let waiting = (muted.wait).off(muted.own_answer, muted.problem.is_some(), cx);
    let list = page.muted.list.clone().unwrap_or_default();
    let mut rows = Vec::new();
    for space in list["mutedSpaces"].as_array().into_iter().flatten() {
        let id = space["spaceId"].as_str().unwrap_or_default();
        let count = space["projectIds"].as_array().map_or(0, Vec::len);
        let note = match count {
            1 => "Space with 1 project".to_string(),
            count => tr_args(
                "Space with {count} projects",
                &[("count", &count.to_string())],
            ),
        };
        rows.push(row(
            g,
            format!("muted-space-{id}"),
            space["name"].as_str().unwrap_or_default(),
            note,
            json!({ "op": "muteSpace", "spaceId": id, "muted": false }),
            waiting,
            cx,
        ));
    }
    for project in list["projects"].as_array().into_iter().flatten() {
        if project["muted"] != true || project["mutedBySpace"] == true {
            continue;
        }
        let id = project["projectId"].as_str().unwrap_or_default();
        rows.push(row(
            g,
            format!("muted-project-{id}"),
            project["name"].as_str().unwrap_or_default(),
            "Project".to_string(),
            json!({ "op": "mute", "projectId": id, "muted": false }),
            waiting,
            cx,
        ));
    }
    if let Some(problem) = page.muted.problem.clone() {
        let title = match known {
            true => "It could not be unmuted",
            false => "What is muted could not be read",
        };
        let again = settings_button(
            &g.p,
            "muted-read-again",
            "Try Again",
            None,
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut GeneralTab, _, cx| {
                page.muted.problem = None;
                read(page, cx);
                cx.notify();
            },
            cx,
        );
        rows.push(setting_row::<GeneralTab>(
            &g.p,
            "muted-problem",
            RowSpec::new(title).description(problem),
            None,
            again,
            cx,
        ));
    }
    if rows.is_empty() {
        let none = setting_row::<GeneralTab>(
            &g.p,
            "muted-none",
            RowSpec::new("Nothing is muted")
                .description("Right click a project or a space to mute it."),
            None,
            gpui::div().into_any_element(),
            cx,
        );
        // Its room only until the first answer.
        rows.push(if known { none } else { unseen(none) });
    }
    settings_section(&g.p, g.section_title("muted", "Muted"), None, None, rows)
        .map(|section| PageBlock::section("muted", section))
}
