//! Project icons by content ref: `ghostex sessions --json --mobile-summary --icon-refs` and
//! `iconRefs=1` on the `sessionsList` stream send `discoveredIconRef` in place of
//! `discoveredIconDataUrl`; `ghostex sessions --json --project-icons <ref,…>` answers the data URLs.
//! `--chosen-icon-refs` and `chosenIconRefs=1` do the same for the icon a user chose: `iconRef` in
//! place of `iconDataUrl`.

use serde_json::{json, Map, Value};

use crate::ghostex_cli::args::{FlagValue, Flags};
use crate::ghostex_cli::output::print_json;
use crate::ghostex_cli::rpc::{call_gxserver_rpc, CliError, CliResult};

/// The most refs one `--project-icons` request may name.
const PROJECT_ICONS_MAX: usize = 32;

/// The ref of a discovered icon: the first 16 hex characters of the SHA-256 of its data URL.
fn icon_ref(data_url: &str) -> String {
    crate::project_icon::icon_content_ref(data_url)
}

/// CDXC:StateSync 2026-11-13 WHY: the phone polls the mobile summary every 5 s over SSH, and the projects' discovered icons (base64 data URLs) were about 80% of its bytes (322 of 411 KB on a real computer), so a phone that asks gets each icon as a content ref and fetches the ones it has not cached with `--project-icons`. The ref is a hash of the data URL, so it holds across CLI runs and gxserver restarts and changes when the icon does. Without `--icon-refs` (or `iconRefs=1` on the stream) the payload is unchanged, so phones at 11.2.1 and later keep working, and a gxserver without this ignores the flag and sends the data URLs.
pub(crate) fn swap_icons_for_refs(summary: &mut Map<String, Value>) {
    swap_space_logos_for_refs(summary);
    let Some(Value::Array(projects)) = summary.get_mut("projects") else {
        return;
    };
    for project in projects {
        let Some(map) = project.as_object_mut() else {
            continue;
        };
        let Some(icon) = map.remove("discoveredIconDataUrl") else {
            continue;
        };
        if let Some(data_url) = icon.as_str().filter(|text| !text.is_empty()) {
            map.insert("discoveredIconRef".to_string(), json!(icon_ref(data_url)));
        }
    }
}

/// CDXC:StateSync 2026-12-25 WHY: the icon chosen in Edit Project travelled inline, so a phone got every chosen icon again with the whole list and with each change to any project (28 KB with six chosen icons, 13 to 15 KB of it per photo), and every 5 s when it polls. It is a flag of its own because phones that already send `--icon-refs` read the chosen icon only from `iconDataUrl` and would lose it; they, and older gxservers that ignore this flag, go on as before.
/// SEE-ALSO: `chosenIconRef` in apps/mobile/app/src/contract/mobileSummary/model.ts.
pub(crate) fn swap_chosen_icons_for_refs(summary: &mut Map<String, Value>) {
    let Some(Value::Array(projects)) = summary.get_mut("projects") else {
        return;
    };
    for project in projects.iter_mut().filter_map(Value::as_object_mut) {
        let Some(icon) = project.remove("iconDataUrl") else {
            continue;
        };
        if let Some(data_url) = icon.as_str().filter(|text| !text.is_empty()) {
            project.insert("iconRef".to_string(), json!(icon_ref(data_url)));
        }
    }
}

/// Each Space's uploaded logo travels the same way as a project icon: `logoRef` in place of `logo`,
/// answered by `--project-icons` (CDXC:Spaces 2026-12-07 in gx-protocol side_state.rs).
fn swap_space_logos_for_refs(summary: &mut Map<String, Value>) {
    let Some(spaces) = summary
        .get_mut("sidebarSpaces")
        .and_then(|state| state.get_mut("spaces"))
        .and_then(Value::as_object_mut)
    else {
        return;
    };
    for space in spaces.values_mut() {
        let Some(map) = space.as_object_mut() else {
            continue;
        };
        let Some(logo) = map.remove("logo") else {
            continue;
        };
        if let Some(data_url) = logo.as_str().filter(|text| !text.is_empty()) {
            map.insert("logoRef".to_string(), json!(icon_ref(data_url)));
        }
    }
}

/// `ghostex sessions --json --project-icons <ref,ref,…>`: `{"ok":true,"icons":{ref: dataUrl}}` for
/// the asked refs that match a project's discovered icon in gxserver's presentation snapshot or the
/// icon chosen for it in the project list (where the summary takes them from); unknown refs are left
/// out.
pub(super) fn project_icons_command(flags: &Flags) -> CliResult<()> {
    let mut wanted: Vec<String> = Vec::new();
    if let Some(FlagValue::Text(list)) = flags.0.get("projectIcons") {
        for item in list
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
        {
            if !wanted.iter().any(|known| known == item) {
                wanted.push(item.to_string());
            }
        }
    }
    if wanted.len() > PROJECT_ICONS_MAX {
        return Err(CliError::Other(format!(
            "--project-icons takes at most {PROJECT_ICONS_MAX} refs."
        )));
    }
    let mut icons = Map::new();
    if !wanted.is_empty() {
        let response = call_gxserver_rpc(
            "/api/readPresentationSnapshot",
            &json!({ "onlySessions": [] }),
            flags,
        )?;
        let snapshot = response.get("snapshot");
        let projects = snapshot
            .and_then(|snapshot| snapshot.get("projects"))
            .and_then(Value::as_array);
        let project_icons = projects
            .into_iter()
            .flatten()
            .filter_map(|project| project.get("discoveredIconDataUrl"));
        // The Spaces' logos answer by ref too (`swap_space_logos_for_refs`).
        let space_logos = snapshot
            .and_then(|snapshot| snapshot.get("sidebarSpaces"))
            .and_then(|state| state.get("spaces"))
            .and_then(Value::as_object)
            .into_iter()
            .flat_map(|spaces| spaces.values())
            .filter_map(|space| space.get("logo"));
        for data_url in project_icons.chain(space_logos) {
            let Some(data_url) = data_url.as_str().filter(|text| !text.is_empty()) else {
                continue;
            };
            let reference = icon_ref(data_url);
            if wanted.contains(&reference) {
                icons.insert(reference, json!(data_url));
            }
        }
        if wanted
            .iter()
            .any(|reference| !icons.contains_key(reference))
        {
            let response = call_gxserver_rpc("/api/listProjects", &json!({ "slim": true }), flags)?;
            for project in response
                .get("projects")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(data_url) = project["identityIcon"]["iconDataUrl"]
                    .as_str()
                    .filter(|text| !text.is_empty())
                else {
                    continue;
                };
                let reference = icon_ref(data_url);
                if wanted.contains(&reference) {
                    icons.insert(reference, json!(data_url));
                }
            }
        }
    }
    print_json(&json!({ "icons": icons, "ok": true }));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_ref_is_the_first_16_hex_of_the_data_urls_sha256() {
        // The phone caches icons by this ref, so it must stay the same across runs and versions.
        assert_eq!(icon_ref("data:image/png;base64,AAAA"), "bde6da8e9d3902a8");
        assert_ne!(
            icon_ref("data:image/png;base64,AAAA"),
            icon_ref("data:image/png;base64,AAAB")
        );
    }

    #[test]
    fn swap_icons_for_refs_sends_refs_and_leaves_the_rest() {
        let mut summary = json!({
            "projects": [
                { "projectId": "P1", "discoveredIconDataUrl": "data:image/png;base64,AAAA" },
                { "projectId": "P2", "discoveredIconDataUrl": "" },
                { "projectId": "P3", "name": "No icon" },
            ],
            "sessions": [{ "sessionId": "G1" }],
        });
        swap_icons_for_refs(summary.as_object_mut().unwrap());
        assert_eq!(
            summary,
            json!({
                "projects": [
                    { "projectId": "P1", "discoveredIconRef": "bde6da8e9d3902a8" },
                    { "projectId": "P2" },
                    { "projectId": "P3", "name": "No icon" },
                ],
                "sessions": [{ "sessionId": "G1" }],
            })
        );
    }

    #[test]
    fn swap_icons_for_refs_leaves_a_summary_without_projects_alone() {
        let mut summary = json!({ "sessions": [] });
        swap_icons_for_refs(summary.as_object_mut().unwrap());
        assert_eq!(summary, json!({ "sessions": [] }));
    }
}
