//! The Notifications page's Muted list: the Spaces and projects that tell the user nothing, each
//! with Unmute (server/src/inbox_list/mutes.rs).

use super::super::super::fields::{
    ButtonVariant, RowSpec, setting_row, settings_button, settings_section,
};
use super::super::super::page::PageBlock;
use super::super::super::store::store_gxserver_rpc;
use super::{GeneralCx, GeneralTab};
use gpui::{AnyElement, Context, IntoElement as _};
use serde_json::{Value, json};
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(10);

fn call(page: &GeneralTab, path: &str, params: Value, cx: &mut Context<GeneralTab>) {
    let this = cx.weak_entity();
    let read_again = path != "/api/readInbox";
    store_gxserver_rpc(
        &page.store.clone(),
        path,
        params,
        TIMEOUT,
        move |result, cx| {
            let _ = this.update(cx, |page, cx| {
                if read_again {
                    call(page, "/api/readInbox", json!({ "fresh": true }), cx);
                } else if let Ok(list) = result {
                    page.muted = Some(list);
                    cx.notify();
                }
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
    unmute: (&'static str, Value),
    cx: &mut Context<GeneralTab>,
) -> AnyElement {
    let button = settings_button(
        &g.p,
        gpui::SharedString::from(format!("{id}-unmute")),
        "Unmute",
        None,
        ButtonVariant::Outline,
        false,
        None,
        move |page: &mut GeneralTab, _, cx| call(page, unmute.0, unmute.1.clone(), cx),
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
    if g.search.is_searching() {
        return None;
    }
    if !page.muted_asked {
        page.muted_asked = true;
        call(page, "/api/readInbox", json!({ "fresh": true }), cx);
    }
    let list = page.muted.clone().unwrap_or_default();
    let mut rows = Vec::new();
    for space in list["mutedSpaces"].as_array().into_iter().flatten() {
        let id = space["spaceId"].as_str().unwrap_or_default();
        let count = space["projectIds"].as_array().map_or(0, Vec::len);
        let note = match count {
            1 => "Space with 1 project".to_string(),
            count => format!("Space with {count} projects"),
        };
        rows.push(row(
            g,
            format!("muted-space-{id}"),
            space["name"].as_str().unwrap_or_default(),
            note,
            (
                "/api/updateInbox",
                json!({ "op": "muteSpace", "spaceId": id, "muted": false }),
            ),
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
            (
                "/api/updateInbox",
                json!({ "op": "mute", "projectId": id, "muted": false }),
            ),
            cx,
        ));
    }
    if rows.is_empty() {
        rows.push(setting_row::<GeneralTab>(
            &g.p,
            "muted-none",
            RowSpec::new("Nothing is muted")
                .description("Right click a project or a space to mute it."),
            None,
            gpui::div().into_any_element(),
            cx,
        ));
    }
    settings_section(&g.p, g.section_title("muted", "Muted"), None, None, rows)
        .map(|section| PageBlock::section("muted", section))
}
