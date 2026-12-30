//! Spaces and project groups as synced keys, and back.
//!
//! Keys are `spaces/<kind>/<field>/<id>`:
//! - `space/exists|name|icon|color|hidden|muted|logo|iconSource|pos/<spaceId>`
//! - `group/exists|title|color|space|pos/<groupId>` (`space` is the Space the group is in, or null)
//! - `repo/place|pos/<repository key>`: where a repository is filed, `{"space": id}`,
//!   `{"group": id}`, `{"space": null}` once it was taken out of every Space, or null (a first
//!   sync's "never filed", and a removal as versions up to 14.0.0 wrote it), and its order there.
//!
//! A repository is the same one on every computer (`unified_sidebar::repo`), so each computer files
//! its own copy of it where the shared entry says. Spaces and groups keep one id everywhere.
//!
//! CDXC:Spaces 2026-11-06 DECISION:
//! User: "we need to rethink spaces", then Q1354 "merge today's Spaces by name" (with a toast saying to name Spaces the same on each computer so they get grouped), Q1355 "kept on every computer" and Q1356 "each machine's tab uses the shared Spaces narrowed to that machine's projects": the same Spaces and groups (same ids, names, icons, colours, order) on every computer, and a repository in the same Space or group on all of them, each computer listing its own copies. Supersedes the desktop pass of 2026-11-05 (gx-core `project_docs::shared`, removed): settings sync in gxserver now keeps them alike (Q1372, "our own per-field merge"), so it works while no desktop app is open and reaches computers the app never shows together.
//!
//! CDXC:SettingsSync 2026-11-06 WHY:
//! Only a Space leaving this computer's document is a deletion. A group also leaves a computer's document when its last project here moves out (gxserver drops empty groups), and a repository when its checkout is removed here, while the other computers still have theirs; so those absences say nothing, and a group is deleted everywhere only through an explicit Ungroup (`group_deleted_edit`). A project this computer cannot share (a worktree, a bot, a hidden one) stays where it is here.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{json, Map, Value};

use super::entries::{SyncConflict, SyncEntry};
use super::hlc::is_seed_hlc;

/// This computer's two documents (normalized, as gxserver stores them) and its shareable projects.
#[derive(Clone, Copy, Debug)]
pub struct LocalSpaces<'a> {
    pub spaces: &'a Value,
    pub collections: &'a Value,
    /// Project id → repository key, for the projects that are filed like their copies elsewhere,
    /// in this computer's project order.
    pub repos: &'a [(String, String)],
}

/// The documents the entries call for on this computer.
#[derive(Clone, Debug, PartialEq)]
pub struct SpacesApplied {
    pub spaces: Value,
    pub collections: Value,
}

fn key(kind: &str, field: &str, id: &str) -> String {
    format!("spaces/{kind}/{field}/{id}")
}

fn parse_key(key: &str) -> Option<(&str, &str, &str)> {
    let mut parts = key.splitn(4, '/');
    if parts.next()? != "spaces" {
        return None;
    }
    Some((parts.next()?, parts.next()?, parts.next()?))
}

/// The edits this computer made since `baseline` (what the last sync left it with; `None` before
/// its first sync, when everything it has is new), as (key, value) pairs; `None` deletes.
pub fn derive_spaces_edits(
    current: LocalSpaces<'_>,
    baseline: Option<LocalSpaces<'_>>,
    entries: &BTreeMap<String, SyncEntry>,
) -> Vec<(String, Option<Value>)> {
    let now = values(current);
    let before = baseline.map(values).unwrap_or_default();
    // After the first sync the places come from `places_moved_here`.
    let mut edits: Vec<(String, Option<Value>)> = now
        .iter()
        .filter(|(key, value)| before.get(*key) != Some(*value))
        .filter(|(key, _)| baseline.is_none() || !is_place_key(key))
        .map(|(key, value)| (key.clone(), Some(value.clone())))
        .collect();
    if let Some(baseline) = baseline {
        let moved = places_moved_here(current, baseline);
        edits.extend(moved.into_iter().map(|(key, place)| (key, Some(place))));
    }
    for key in before.keys() {
        if !now.contains_key(key)
            && parse_key(key).is_some_and(|(kind, field, _)| kind == "space" && field == "exists")
        {
            edits.push((key.clone(), None));
        }
    }
    let pos = |kind: &str, id: &str| -> Option<f64> {
        entries
            .get(&key(kind, "pos", id))
            .and_then(|entry| entry.value.as_ref())
            .and_then(Value::as_f64)
    };
    // CDXC:SettingsSync 2026-11-12 WHY:
    // Only a list this computer reordered (or filled) since the last sync writes positions. Every list used to be compared with the entries' positions on each step, and a step runs right after another computer's entries are merged, so the computer receiving a reorder saw its own old order as "out of order", stamped it as a newer edit and undid the reorder everywhere: the Spaces' order never synced (found proving Sidebar organization sync on two throwaway gxservers).
    let before_lists = baseline.map(order_lists).unwrap_or_default();
    let now_lists = order_lists(current);
    for ((kind, container), ids) in &now_lists {
        if baseline.is_some() && before_lists.get(&(*kind, container.clone())) == Some(ids) {
            continue;
        }
        for (id, position) in order_edits(ids, |id| pos(kind, id)) {
            edits.push((key(kind, "pos", &id), Some(json!(position))));
        }
    }
    edits
}

fn is_place_key(key: &str) -> bool {
    parse_key(key).is_some_and(|(kind, field, _)| kind == "repo" && field == "place")
}

/// The place of every repository with a project the user filed or moved here since `baseline`, so
/// one of several checkouts moved speaks for the repository, and of every filed repository `baseline`
/// doesn't know. A repository whose last filed checkout here was taken out is `{"space": null}`; one
/// taken out while another stays filed changes only this computer (`checkouts_kept_out`).
///
/// CDXC:SettingsSync 2026-12-22 WHY:
/// Each project is compared with its own place at the last sync, never the repository's place then and now: with two checkouts in one Space, one taken out and put back between two exchanges left the repository's place looking unchanged, so the removal stayed the shared entry and took both out; and whichever checkout was worked in last is listed first, so its place undid a move of the other one.
/// A project added here that is in no Space yet says nothing: it takes the place the other computers gave it, now or once they sync (the user: "a project that exists on one device but not another keeps its place and appears when it is added there"). Its "nowhere" used to go out as an edit newer than the other computers' arrangement and took it out of its Space on every computer; the 2026-11-12 fix covered only a repository new to this computer, so a second checkout of a filed one, or one removed and added back between two rounds, still did.
/// A removal is written as an object, not as JSON null: every version since 11.0.0 reads an object without a Space or group as "nowhere", while versions before 13.9.0 ignore a null. As a null, a removal never reached such a computer, which on its update would then find the null it had ignored and put the project back everywhere (`places_kept_over_null`).
fn places_moved_here(
    current: LocalSpaces<'_>,
    baseline: LocalSpaces<'_>,
) -> BTreeMap<String, Value> {
    let (now, before) = (project_places(current), project_places(baseline));
    let mut moved = BTreeMap::new();
    for (project, repo) in current.repos {
        let new_here = !baseline.repos.iter().any(|(_, known)| known == repo);
        let place = match (now.get(project), before.get(project)) {
            (Some(place), was) if was != Some(place) || new_here => place.clone(),
            (None, Some(_))
                if baseline.repos.iter().any(|(id, _)| id == project)
                    && !current
                        .repos
                        .iter()
                        .any(|(other, known)| known == repo && now.contains_key(other)) =>
            {
                json!({ "space": null })
            }
            _ => continue,
        };
        moved.entry(key("repo", "place", repo)).or_insert(place);
    }
    moved
}

/// The checkouts here that are in no Space although their repository is filed: the ones taken out
/// since `baseline` while another checkout stayed, and the ones of `known` (what the last step kept
/// out) not filed since. Read after this computer's edits went into `entries`; a repository that is
/// in no Space itself keeps none out, so filing it again files every checkout.
///
/// CDXC:SettingsSync 2026-12-22 WHY:
/// One entry holds a repository's place for every checkout of it on every computer, so it can't say that one of two folders was taken out: written as a removal it emptied the Space of the folder nobody touched, here and elsewhere, and left alone it put the removed folder back. The folder taken out is remembered on this computer only, which needs nothing from the computers on older versions.
pub fn checkouts_kept_out(
    current: LocalSpaces<'_>,
    baseline: Option<LocalSpaces<'_>>,
    entries: &BTreeMap<String, SyncEntry>,
    known: &BTreeSet<String>,
) -> BTreeSet<String> {
    let now = project_places(current);
    let before = baseline.map(project_places).unwrap_or_default();
    let value = |kind: &str, field: &str, id: &str| {
        entries
            .get(&key(kind, field, id))
            .and_then(|entry| entry.value.as_ref())
    };
    let live = |kind: &str, id: &str| value(kind, "exists", id) == Some(&Value::Bool(true));
    let filed = |repo: &str| {
        let place = value("repo", "place", repo);
        let named = |kind: &str| place.and_then(|place| place.get(kind)?.as_str());
        match (named("group"), named("space")) {
            (Some(group), _) => {
                live("group", group)
                    || value("group", "space", group)
                        .and_then(Value::as_str)
                        .is_some_and(|space| live("space", space))
            }
            (None, Some(space)) => live("space", space),
            (None, None) => false,
        }
    };
    current
        .repos
        .iter()
        .filter(|(project, repo)| {
            !now.contains_key(project)
                && (known.contains(project) || before.contains_key(project))
                && filed(repo)
        })
        .map(|(project, _)| project.clone())
        .collect()
}

/// The places this computer kept although the shared entry is null, as edits that write them back
/// for every computer: the ones `baseline` (what the last sync left here) files in a Space or
/// group that still exists. Once `settled`, only a null no one meant as a removal counts: a seed's.
///
/// CDXC:SettingsSync 2026-12-22 WHY:
/// Until #1917 (13.9.0) a null place was ignored and the guide said that taking a project out of every Space applies on that computer only, so nulls months old sat in the entries while computers kept their Spaces. #1917 made null a removal, and the next exchange that brought anything at all (a setting a new version writes) took those projects out of their Spaces. So once per computer, before it merges anything, what it kept is written as an ordinary edit: the entry then says it, every computer files the project the same way, and no later start writes it again. A null that arrives after that is a removal (#1912).
/// A seed's null is never one: it says that a computer had the project in no Space when it first synced, and with an older start it beat the place a computer joining later had for it.
pub fn places_kept_over_null(
    baseline: LocalSpaces<'_>,
    entries: &BTreeMap<String, SyncEntry>,
    settled: bool,
) -> Vec<(String, Option<Value>)> {
    let live = |kind: &str, id: Option<&Value>| {
        id.and_then(Value::as_str)
            .and_then(|id| entries.get(&key(kind, "exists", id)))
            .is_some_and(|entry| entry.value == Some(Value::Bool(true)))
    };
    values(baseline)
        .into_iter()
        .filter(|(key, place)| {
            is_place_key(key)
                && (live("space", place.get("space")) || live("group", place.get("group")))
                && entries.get(key).is_some_and(|entry| {
                    entry.value.as_ref().is_none_or(Value::is_null)
                        && (!settled || is_seed_hlc(&entry.hlc))
                })
        })
        .map(|(key, place)| (key, Some(place)))
        .collect()
}

/// The entry that takes a repository's projects out of the Space or group they were in: the
/// deletion of the group or Space its place names, what took its group out of its Space when the
/// group is still there, or else the place.
pub fn entry_taking_out<'a>(
    entries: &'a BTreeMap<String, SyncEntry>,
    repo: &str,
) -> Option<&'a SyncEntry> {
    let place = entries.get(&key("repo", "place", repo))?;
    let deletion_of = |kind: &str, id: &str| {
        entries
            .get(&key(kind, "exists", id))
            .filter(|entry| entry.value != Some(Value::Bool(true)))
    };
    let named = |kind: &str| place.value.as_ref()?.get(kind)?.as_str();
    let deleted = |kind: &str| deletion_of(kind, named(kind)?);
    let group_left_space = || {
        let filed = entries.get(&key("group", "space", named("group")?))?;
        match filed.value.as_ref().and_then(Value::as_str) {
            Some(space) => deletion_of("space", space),
            None => Some(filed),
        }
    };
    Some(
        deleted("group")
            .or_else(group_left_space)
            .or_else(|| deleted("space"))
            .unwrap_or(place),
    )
}

/// The ordered lists of a computer's documents, by kind and container: the Spaces, the groups,
/// and each group's and Space's repositories.
fn order_lists(local: LocalSpaces<'_>) -> BTreeMap<(&'static str, String), Vec<String>> {
    let mut lists = BTreeMap::new();
    lists.insert(
        ("space", String::new()),
        ordered_ids(local.spaces, "spaces"),
    );
    lists.insert(
        ("group", String::new()),
        ordered_ids(local.collections, "collections"),
    );
    let repo_of: BTreeMap<&str, &str> = local
        .repos
        .iter()
        .map(|(project, repo)| (project.as_str(), repo.as_str()))
        .collect();
    for (container, projects) in members_by_container(local) {
        let mut repos: Vec<String> = Vec::new();
        for project in projects {
            if let Some(repo) = repo_of.get(project.as_str()) {
                if !repos.iter().any(|known| known == repo) {
                    repos.push((*repo).to_string());
                }
            }
        }
        lists.insert(("repo", container), repos);
    }
    lists
}

/// What this computer's documents say, as synced keys (positions aside).
fn values(local: LocalSpaces<'_>) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let mut group_space: BTreeMap<String, String> = BTreeMap::new();
    for (space_id, space) in ordered(local.spaces, "spaces") {
        out.insert(key("space", "exists", &space_id), json!(true));
        for field in ["name", "icon", "color"] {
            if let Some(text) = space.get(field).and_then(Value::as_str) {
                out.insert(key("space", field, &space_id), json!(text));
            }
        }
        // Hide Space (CDXC:Spaces 2026-11-21 in sidebar_view/spaces.rs `Space::shown`), `false`
        // too so an Unhide reaches the other computers. An older computer ignores the key.
        out.insert(
            key("space", "hidden", &space_id),
            json!(space
                .get("hidden")
                .and_then(Value::as_bool)
                .unwrap_or(false)),
        );
        // Mute space, `false` too for the same reason.
        out.insert(
            key("space", "muted", &space_id),
            json!(space.get("muted").and_then(Value::as_bool).unwrap_or(false)),
        );
        // The uploaded logo (CDXC:Spaces 2026-12-07 in gx-protocol side_state.rs `is_space_logo`),
        // `""` for none so a Remove logo reaches the other computers. An older computer ignores it.
        out.insert(
            key("space", "logo", &space_id),
            json!(space.get("logo").and_then(Value::as_str).unwrap_or("")),
        );
        // The icon choice (CDXC:Spaces 2026-12-22 in gx-protocol space_icon.rs), `""` for none so
        // switching back reaches the other computers. An older computer carries the key on
        // without reading it.
        out.insert(
            key("space", "iconSource", &space_id),
            json!(space
                .get("iconSource")
                .and_then(Value::as_str)
                .unwrap_or("")),
        );
        for group in strings(space.get("memberCollectionIds")) {
            group_space.entry(group).or_insert_with(|| space_id.clone());
        }
    }
    for (group_id, group) in ordered(local.collections, "collections") {
        out.insert(key("group", "exists", &group_id), json!(true));
        for field in ["title", "color"] {
            if let Some(text) = group.get(field).and_then(Value::as_str) {
                out.insert(key("group", field, &group_id), json!(text));
            }
        }
        out.insert(
            key("group", "space", &group_id),
            group_space
                .get(&group_id)
                .map_or(Value::Null, |space| json!(space)),
        );
    }
    // Of several checkouts of a repository, the first one that is filed says where it is.
    let places = project_places(local);
    for (project, repo) in local.repos {
        let place = out.entry(key("repo", "place", repo)).or_insert(Value::Null);
        if place.is_null() {
            *place = places.get(project).cloned().unwrap_or(Value::Null);
        }
    }
    out
}

/// Each filed project's place, `{"group": id}` or `{"space": id}`.
fn project_places(local: LocalSpaces<'_>) -> BTreeMap<String, Value> {
    let mut places = BTreeMap::new();
    for (group_id, group) in ordered(local.collections, "collections") {
        for project in strings(group.get("projectIds")) {
            places
                .entry(project)
                .or_insert_with(|| json!({ "group": group_id }));
        }
    }
    for (space_id, space) in ordered(local.spaces, "spaces") {
        for project in strings(space.get("memberProjectIds")) {
            places
                .entry(project)
                .or_insert_with(|| json!({ "space": space_id }));
        }
    }
    places
}

/// New positions for the ids of a list whose stored positions don't follow its order (or that
/// have none yet), leaving every id that is already in order alone.
pub(crate) fn order_edits(ids: &[String], pos: impl Fn(&str) -> Option<f64>) -> Vec<(String, f64)> {
    let mut edits = Vec::new();
    let mut previous = f64::NEG_INFINITY;
    for (index, id) in ids.iter().enumerate() {
        if let Some(position) = pos(id).filter(|position| *position > previous) {
            previous = position;
            continue;
        }
        let next = ids[index + 1..]
            .iter()
            .filter_map(|id| pos(id))
            .find(|position| *position > previous);
        let position = match (previous.is_finite(), next) {
            (true, Some(next)) => (previous + next) / 2.0,
            (false, Some(next)) => next - 1.0,
            (true, None) => previous + 1.0,
            (false, None) => 0.0,
        };
        edits.push((id.clone(), position));
        previous = position;
    }
    edits
}

/// Where a project goes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Placement {
    Group(String),
    Space(String),
    Nowhere,
}

/// This computer's documents rebuilt from the entries. A project of `kept_out`
/// ([`checkouts_kept_out`]) stays in no Space.
pub fn apply_spaces_entries(
    entries: &BTreeMap<String, SyncEntry>,
    local: LocalSpaces<'_>,
    kept_out: &BTreeSet<String>,
) -> SpacesApplied {
    let value_of = |kind: &str, field: &str, id: &str| {
        entries
            .get(&key(kind, field, id))
            .and_then(|entry| entry.value.as_ref())
    };
    let live = |kind: &str, id: &str| value_of(kind, "exists", id) == Some(&Value::Bool(true));
    let sorted_live = |kind: &str| {
        let mut ids: Vec<(f64, String)> = entries
            .keys()
            .filter_map(|key| parse_key(key))
            .filter(|(k, field, id)| *k == kind && *field == "exists" && live(kind, id))
            .map(|(_, _, id)| {
                (
                    value_of(kind, "pos", id)
                        .and_then(Value::as_f64)
                        .unwrap_or(f64::MAX),
                    id.to_string(),
                )
            })
            .collect();
        ids.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        ids.into_iter().map(|(_, id)| id).collect::<Vec<_>>()
    };
    let spaces = sorted_live("space");
    let groups = sorted_live("group");
    let group_space = |group: &str| -> Option<String> {
        value_of("group", "space", group)
            .and_then(Value::as_str)
            .filter(|space| live("space", space))
            .map(str::to_string)
    };
    let resolve = |placement: Placement| match placement {
        Placement::Group(group) if live("group", &group) => Placement::Group(group),
        Placement::Group(group) => group_space(&group).map_or(Placement::Nowhere, Placement::Space),
        Placement::Space(space) if live("space", &space) => Placement::Space(space),
        Placement::Space(_) | Placement::Nowhere => Placement::Nowhere,
    };

    // Where each project is here now, in this computer's order.
    let mut current: Vec<(String, Placement)> = Vec::new();
    for (group_id, group) in ordered(local.collections, "collections") {
        for project in strings(group.get("projectIds")) {
            if !current.iter().any(|(known, _)| *known == project) {
                current.push((project, Placement::Group(group_id.clone())));
            }
        }
    }
    for (space_id, space) in ordered(local.spaces, "spaces") {
        for project in strings(space.get("memberProjectIds")) {
            if !current.iter().any(|(known, _)| *known == project) {
                current.push((project, Placement::Space(space_id.clone())));
            }
        }
    }
    let repo_of: BTreeMap<&str, &str> = local
        .repos
        .iter()
        .map(|(project, repo)| (project.as_str(), repo.as_str()))
        .collect();
    let place_of_repo = |repo: &str| -> Option<Placement> {
        // CDXC:SettingsSync 2026-12-20 WHY:
        // #1912: a removal from a version up to 14.0.0 travels as JSON null, decoded as SyncEntry.value = None.
        // Only a missing key should keep the local placement on reconnect; a null this computer had been ignoring is settled before it gets here (`places_kept_over_null`).
        let entry = entries.get(&key("repo", "place", repo))?;
        Some(match entry.value.as_ref() {
            Some(Value::Object(place)) => match (
                place.get("group").and_then(Value::as_str),
                place.get("space").and_then(Value::as_str),
            ) {
                (Some(group), _) => Placement::Group(group.to_string()),
                (None, Some(space)) => Placement::Space(space.to_string()),
                (None, None) => Placement::Nowhere,
            },
            _ => Placement::Nowhere,
        })
    };
    let mut placed: Vec<(String, Placement)> = Vec::new();
    for (project, repo) in local.repos {
        let here = current
            .iter()
            .find(|(known, _)| known == project)
            .map(|(_, placement)| placement.clone())
            .unwrap_or(Placement::Nowhere);
        let shared = place_of_repo(repo).filter(|_| !kept_out.contains(project));
        placed.push((project.clone(), resolve(shared.unwrap_or(here))));
    }
    for (project, placement) in &current {
        if !repo_of.contains_key(project.as_str()) {
            placed.push((project.clone(), resolve(placement.clone())));
        }
    }
    let repo_pos = |project: &str| -> f64 {
        repo_of
            .get(project)
            .and_then(|repo| value_of("repo", "pos", repo))
            .and_then(Value::as_f64)
            .unwrap_or(f64::MAX)
    };
    let members_of = |placement: &Placement| -> Vec<String> {
        let mut members: Vec<(usize, &String)> = placed
            .iter()
            .enumerate()
            .filter(|(_, (_, at))| at == placement)
            .map(|(index, (project, _))| (index, project))
            .collect();
        members.sort_by(|a, b| repo_pos(a.1).total_cmp(&repo_pos(b.1)).then(a.0.cmp(&b.0)));
        members
            .into_iter()
            .map(|(_, project)| project.clone())
            .collect()
    };
    let local_text = |document: &Value, list: &str, id: &str, field: &str| -> Option<String> {
        document
            .get(list)
            .and_then(|items| items.get(id))
            .and_then(|item| item.get(field))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let text = |kind: &str, field: &str, id: &str, document: &Value, list: &str, fallback: &str| {
        value_of(kind, field, id)
            .and_then(Value::as_str)
            .map(str::to_string)
            .or_else(|| local_text(document, list, id, field))
            .unwrap_or_else(|| fallback.to_string())
    };

    let mut collections = Map::new();
    let mut collection_order = Vec::new();
    for group in &groups {
        let project_ids = members_of(&Placement::Group(group.clone()));
        if project_ids.is_empty() {
            continue;
        }
        collections.insert(
            group.clone(),
            json!({
                "collectionId": group,
                "title": text("group", "title", group, local.collections, "collections", "Group"),
                "color": text("group", "color", group, local.collections, "collections", ""),
                "projectIds": project_ids,
            }),
        );
        collection_order.push(json!(group));
    }
    let next_number = local
        .collections
        .get("nextCollectionNumber")
        .cloned()
        .unwrap_or(json!(1));
    let mut space_map = Map::new();
    let mut space_order = Vec::new();
    for space in &spaces {
        let member_collection_ids: Vec<&String> = groups
            .iter()
            .filter(|group| collections.contains_key(*group))
            .filter(|group| group_space(group).as_deref() == Some(space.as_str()))
            .collect();
        let mut entry = json!({
            "spaceId": space,
            "name": text("space", "name", space, local.spaces, "spaces", "Space"),
            "icon": text("space", "icon", space, local.spaces, "spaces", ""),
            "color": text("space", "color", space, local.spaces, "spaces", ""),
            "memberCollectionIds": member_collection_ids,
            "memberProjectIds": members_of(&Placement::Space(space.clone())),
        });
        if let Some(workspace) = local_text(local.spaces, "spaces", space, "workspaceId") {
            entry["workspaceId"] = json!(workspace);
        }
        let hidden = value_of("space", "hidden", space)
            .and_then(Value::as_bool)
            .or_else(|| {
                local
                    .spaces
                    .get("spaces")
                    .and_then(|spaces| spaces.get(space.as_str()))
                    .and_then(|local| local.get("hidden"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        entry["hidden"] = json!(hidden);
        let muted = value_of("space", "muted", space)
            .and_then(Value::as_bool)
            .or_else(|| {
                local
                    .spaces
                    .get("spaces")
                    .and_then(|spaces| spaces.get(space.as_str()))
                    .and_then(|local| local.get("muted"))
                    .and_then(Value::as_bool)
            })
            .unwrap_or(false);
        entry["muted"] = json!(muted);
        let logo = value_of("space", "logo", space)
            .and_then(|value| value.as_str().map(str::to_string))
            .or_else(|| local_text(local.spaces, "spaces", space, "logo"))
            .filter(|logo| ghostex_gx_protocol::is_space_logo(logo));
        entry["logo"] = json!(logo);
        let icon_source = value_of("space", "iconSource", space)
            .and_then(|value| value.as_str().map(str::to_string))
            .or_else(|| local_text(local.spaces, "spaces", space, "iconSource"));
        entry["iconSource"] = json!(icon_source
            .as_deref()
            .and_then(ghostex_gx_protocol::space_icon_source));
        space_map.insert(space.clone(), entry);
        space_order.push(json!(space));
    }
    SpacesApplied {
        spaces: json!({ "order": space_order, "spaces": space_map }),
        collections: json!({
            "collections": collections,
            "order": collection_order,
            "nextCollectionNumber": next_number,
        }),
    }
}

/// On the first sync between two computers, Spaces (and groups) with the same name become one:
/// the one with the smaller id stays and the others' contents move into it.
///
/// CDXC:SettingsSync 2026-11-06 WHY:
/// The user chose to merge Spaces by name the first time two computers' Spaces meet (Q1354, CDXC:Spaces 2026-11-06 above). Every computer picks the same survivor from the same entries, so the edits two computers make for one pair agree instead of conflicting. After the first sync only ids match, so a later rename into an existing name doesn't swallow a Space.
pub fn merge_spaces_by_name(entries: &BTreeMap<String, SyncEntry>) -> Vec<(String, Option<Value>)> {
    let mut edits = Vec::new();
    for (kind, name_field, place_field) in [("space", "name", "space"), ("group", "title", "group")]
    {
        let mut by_name: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for key_text in entries.keys() {
            let Some((k, field, id)) = parse_key(key_text) else {
                continue;
            };
            if k != kind || field != "exists" {
                continue;
            }
            let value = |field: &str| {
                entries
                    .get(&key(kind, field, id))
                    .and_then(|e| e.value.clone())
            };
            if value("exists") != Some(Value::Bool(true)) {
                continue;
            }
            let Some(name) = value(name_field).and_then(|name| name.as_str().map(str::to_string))
            else {
                continue;
            };
            let name = name.trim().to_lowercase();
            if !name.is_empty() {
                by_name.entry(name).or_default().insert(id.to_string());
            }
        }
        for ids in by_name.values().filter(|ids| ids.len() > 1) {
            let mut ids = ids.iter();
            let Some(survivor) = ids.next() else {
                continue;
            };
            for duplicate in ids {
                edits.push((key(kind, "exists", duplicate), None));
                for (key_text, entry) in entries {
                    let Some((k, field, _)) = parse_key(key_text) else {
                        continue;
                    };
                    let points_here = entry.value.as_ref().and_then(|value| {
                        if k == "repo" && field == "place" {
                            value.get(place_field).and_then(Value::as_str)
                        } else if kind == "space" && k == "group" && field == "space" {
                            value.as_str()
                        } else {
                            None
                        }
                    }) == Some(duplicate.as_str());
                    if points_here {
                        let moved = if k == "repo" {
                            json!({ place_field: survivor })
                        } else {
                            json!(survivor)
                        };
                        edits.push((key_text.clone(), Some(moved)));
                    }
                }
            }
        }
    }
    edits
}

/// Two computers meeting for the first time hold Spaces whose names don't all match, so the toast
/// asks to name Spaces alike (Q1354): only Spaces with the same name became one.
pub fn spaces_named_apart(here: &BTreeMap<String, SyncEntry>, incoming: &[SyncEntry]) -> bool {
    fn names<'a>(entries: impl Iterator<Item = &'a SyncEntry> + Clone) -> BTreeSet<String> {
        let value = |key: &str| {
            entries
                .clone()
                .find(|entry| entry.key == key)
                .and_then(|entry| entry.value.clone())
        };
        entries
            .clone()
            .filter_map(|entry| {
                let (kind, field, id) = parse_key(&entry.key)?;
                (kind == "space" && field == "exists" && entry.value == Some(Value::Bool(true)))
                    .then(|| value(&key("space", "name", id)))
                    .flatten()
                    .and_then(|name| name.as_str().map(|name| name.trim().to_lowercase()))
            })
            .collect()
    }
    let mine = names(here.values());
    let theirs = names(incoming.iter());
    !mine.is_empty() && !theirs.is_empty() && mine != theirs
}

const NOT_IN_A_SPACE: &str = "not in a Space";

/// One plain sentence about a conflict on a Spaces key for the "changed on X · Undo" note, or
/// `None` for one not worth a note (an order change).
pub fn describe_spaces_key(
    conflict: &SyncConflict,
    entries: &BTreeMap<String, SyncEntry>,
) -> Option<String> {
    let (kind, field, id) = parse_key(&conflict.kept.key)?;
    if field == "pos" {
        return None;
    }
    let name_of = |kind: &str, id: &str| -> String {
        let field = if kind == "group" { "title" } else { "name" };
        entries
            .get(&key(kind, field, id))
            .and_then(|entry| entry.value.as_ref())
            .and_then(Value::as_str)
            .unwrap_or(id)
            .to_string()
    };
    let show = |value: &Option<Value>| -> String {
        match value {
            // A place of "nowhere" is JSON null, which arrives as no value: the project (or a
            // group's Space) was taken out of its Space, nothing was deleted (#488 follow-up).
            None if kind == "repo" || field == "space" => NOT_IN_A_SPACE.to_string(),
            None => "deleted".to_string(),
            Some(Value::Bool(true)) => "kept".to_string(),
            Some(Value::String(text)) if field == "space" => {
                format!("in Space “{}”", name_of("space", text))
            }
            Some(Value::String(text)) => format!("“{text}”"),
            Some(Value::Null) => NOT_IN_A_SPACE.to_string(),
            Some(Value::Object(place)) => match (
                place.get("group").and_then(Value::as_str),
                place.get("space").and_then(Value::as_str),
            ) {
                (Some(group), _) => format!("in group “{}”", name_of("group", group)),
                (None, Some(space)) => format!("in Space “{}”", name_of("space", space)),
                _ => NOT_IN_A_SPACE.to_string(),
            },
            Some(other) => other.to_string(),
        }
    };
    // Hide Space (CDXC:Spaces 2026-11-21 in sidebar_view/spaces.rs `Space::shown`): a true or
    // false, said as hidden or shown rather than through the generic value words below.
    if (kind, field) == ("space", "hidden") {
        let state = |value: &Option<Value>| match value {
            Some(Value::Bool(true)) => "hidden",
            _ => "shown",
        };
        return Some(format!(
            "Space “{}” is {}, as on {}; {} had it {}.",
            name_of("space", id),
            state(&conflict.kept.value),
            conflict.kept.origin_name,
            conflict.lost.origin_name,
            state(&conflict.lost.value),
        ));
    }
    if (kind, field) == ("space", "muted") {
        let state = |value: &Option<Value>| match value {
            Some(Value::Bool(true)) => "muted",
            _ => "not muted",
        };
        return Some(format!(
            "Space “{}” is {}, as on {}; {} had it {}.",
            name_of("space", id),
            state(&conflict.kept.value),
            conflict.kept.origin_name,
            conflict.lost.origin_name,
            state(&conflict.lost.value),
        ));
    }
    // A logo is a picture, never shown as its data: said as changed or removed.
    if (kind, field) == ("space", "logo") {
        let state = |value: &Option<Value>| match value {
            Some(Value::String(text)) if !text.is_empty() => "a logo",
            _ => "no logo",
        };
        return Some(format!(
            "Space “{}” has {}, as on {}; {} had {}.",
            name_of("space", id),
            state(&conflict.kept.value),
            conflict.kept.origin_name,
            conflict.lost.origin_name,
            state(&conflict.lost.value),
        ));
    }
    // The icon choice, in the Space editor's words.
    if (kind, field) == ("space", "iconSource") {
        let state = |value: &Option<Value>| {
            let source = value.as_ref().and_then(Value::as_str);
            match source.unwrap_or_default() {
                "color" => "its color only",
                "logo" => "its uploaded logo",
                source if source.starts_with("firstProject") => "its first project's icon",
                _ => "its own icon",
            }
        };
        return Some(format!(
            "Space “{}” shows {}, as on {}; {} had {}.",
            name_of("space", id),
            state(&conflict.kept.value),
            conflict.kept.origin_name,
            conflict.lost.origin_name,
            state(&conflict.lost.value),
        ));
    }
    let subject = match (kind, field) {
        ("space", "name") => "A Space's name".to_string(),
        ("space", "exists") => format!("Space “{}”", name_of("space", id)),
        ("space", other) => format!("The {} of Space “{}”", noun(other), name_of("space", id)),
        ("group", "title") => "A group's name".to_string(),
        ("group", "exists") | ("group", "space") => format!("Group “{}”", name_of("group", id)),
        ("group", other) => format!("The {} of group “{}”", noun(other), name_of("group", id)),
        ("repo", _) => repo_label(id),
        _ => return None,
    };
    if (kind, field) == ("repo", "place") && show(&conflict.kept.value) == NOT_IN_A_SPACE {
        return Some(format!(
            "{subject} was taken out of its Space on {} (it was {} from {}).",
            conflict.kept.origin_name,
            show(&conflict.lost.value),
            conflict.lost.origin_name,
        ));
    }
    Some(format!(
        "{subject} is {} from {}, replacing {} from {}.",
        show(&conflict.kept.value),
        conflict.kept.origin_name,
        show(&conflict.lost.value),
        conflict.lost.origin_name,
    ))
}

fn noun(field: &str) -> &str {
    match field {
        "color" => "colour",
        other => other,
    }
}

/// The key a GBot's place syncs under, among the repositories': the bot's id, which it keeps when
/// it moves to another computer.
pub fn gbot_key(bot_id: &str) -> String {
    format!("{GBOT_KEY}{bot_id}")
}

pub fn is_gbot_key(repo: &str) -> bool {
    repo.starts_with(GBOT_KEY)
}

const GBOT_KEY: &str = "gbot:";

fn repo_label(repo: &str) -> String {
    if is_gbot_key(repo) {
        return "a GBot".to_string();
    }
    let repository = crate::unified_sidebar::repository_of_project_key(repo);
    let name = repository
        .trim_start_matches("dir:")
        .rsplit('/')
        .next()
        .unwrap_or(repository);
    // A folder of a repository (`github.com/o/monorepo#trading`) reads `monorepo/trading`.
    match repo
        .strip_prefix(repository)
        .and_then(|rest| rest.strip_prefix('#'))
    {
        Some(folder) => format!("{name}/{folder}"),
        None => name.to_string(),
    }
}

/// The edit that deletes a group on every computer (the user's Ungroup).
pub fn group_deleted_edit(group_id: &str) -> (String, Option<Value>) {
    (key("group", "exists", group_id), None)
}

/// A document's items in its `order`, then any it holds outside the order.
pub(super) fn ordered<'a>(document: &'a Value, list: &str) -> Vec<(String, &'a Value)> {
    let Some(items) = document.get(list).and_then(Value::as_object) else {
        return Vec::new();
    };
    ordered_ids(document, list)
        .into_iter()
        .filter_map(|id| items.get(&id).map(|item| (id, item)))
        .collect()
}

fn ordered_ids(document: &Value, list: &str) -> Vec<String> {
    let Some(items) = document.get(list).and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut ids: Vec<String> = strings(document.get("order"))
        .into_iter()
        .filter(|id| items.contains_key(id))
        .collect();
    for id in items.keys() {
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    ids
}

/// Each group's and each Space's own projects, in their order.
fn members_by_container(local: LocalSpaces<'_>) -> BTreeMap<String, Vec<String>> {
    let mut out = BTreeMap::new();
    for (group_id, group) in ordered(local.collections, "collections") {
        out.insert(
            format!("group:{group_id}"),
            strings(group.get("projectIds")),
        );
    }
    for (space_id, space) in ordered(local.spaces, "spaces") {
        out.insert(
            format!("space:{space_id}"),
            strings(space.get("memberProjectIds")),
        );
    }
    out
}

pub(super) fn strings(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(key: &str, value: Value) -> (String, SyncEntry) {
        (
            key.to_string(),
            SyncEntry {
                key: key.to_string(),
                value: Some(value),
                hlc: "0000000000002-000000-S1a".to_string(),
                parent: None,
                origin: "S1a".to_string(),
                origin_name: "Studio".to_string(),
            },
        )
    }

    fn spaces(order: &[&str]) -> Value {
        let items: Map<String, Value> = order
            .iter()
            .map(|id| {
                (
                    id.to_string(),
                    json!({ "spaceId": id, "name": id, "memberCollectionIds": [], "memberProjectIds": [] }),
                )
            })
            .collect();
        json!({ "order": order, "spaces": items })
    }

    #[test]
    fn a_kept_place_is_written_back_only_over_a_null_no_one_meant_and_into_a_live_space() {
        let place = "spaces/repo/place/github.com/acme/films";
        let mut documents = spaces(&["work"]);
        documents["spaces"]["work"]["memberProjectIds"] = json!(["P1"]);
        let collections = json!({ "collections": {}, "order": [] });
        let repos = [("P1".to_string(), "github.com/acme/films".to_string())];
        let baseline = LocalSpaces {
            spaces: &documents,
            collections: &collections,
            repos: &repos,
        };
        let holding = |space: Value, value: Option<Value>, hlc: &str| {
            let mut entries: BTreeMap<String, SyncEntry> = [
                entry("spaces/space/exists/work", space),
                entry(place, json!(0)),
            ]
            .into_iter()
            .collect();
            let held = entries.get_mut(place).expect("place");
            held.value = value;
            held.hlc = hlc.to_string();
            entries
        };
        let edit = "1795903745398-000000-S1a";
        let seed = "0998205834506-000000-S1a";
        let written = vec![(place.to_string(), Some(json!({ "space": "work" })))];
        let kept = |entries: &BTreeMap<String, SyncEntry>, settled| {
            places_kept_over_null(baseline, entries, settled)
        };

        let ignored = holding(json!(true), None, edit);
        assert_eq!(kept(&ignored, false), written);
        assert!(kept(&ignored, true).is_empty());
        assert_eq!(kept(&holding(json!(true), None, seed), true), written);
        // A removal written by this version, a deleted Space and a missing key all stand.
        let removal = holding(json!(true), Some(json!({ "space": null })), edit);
        assert!(kept(&removal, false).is_empty());
        assert!(kept(&holding(json!(false), None, edit), false).is_empty());
        assert!(kept(&BTreeMap::new(), false).is_empty());
    }

    #[test]
    fn a_reorder_from_another_computer_is_not_written_back() {
        let collections = json!({ "collections": {}, "order": [] });
        let synced = spaces(&["work", "play"]);
        let local = |document| LocalSpaces {
            spaces: document,
            collections: &collections,
            repos: &[],
        };
        // The laptop moved Play first: its edit puts Work after Play.
        let mut entries: BTreeMap<String, SyncEntry> = [
            entry("spaces/space/exists/work", json!(true)),
            entry("spaces/space/exists/play", json!(true)),
            entry("spaces/space/pos/work", json!(0.0)),
            entry("spaces/space/pos/play", json!(1.0)),
        ]
        .into_iter()
        .collect();
        let reordered = spaces(&["play", "work"]);
        let laptop = derive_spaces_edits(local(&reordered), Some(local(&synced)), &entries);
        assert_eq!(
            laptop,
            vec![("spaces/space/pos/work".to_string(), Some(json!(2.0)))]
        );
        entries.extend([entry("spaces/space/pos/work", json!(2.0))]);

        // The studio still lists Work first until it applies the entries: that is no edit of its
        // own, and applying gives it the laptop's order.
        let studio = derive_spaces_edits(local(&synced), Some(local(&synced)), &entries);
        assert!(studio.is_empty(), "{studio:?}");
        let applied = apply_spaces_entries(&entries, local(&synced), &BTreeSet::new());
        assert_eq!(applied.spaces["order"], json!(["play", "work"]));
    }

    /// First project's icon chosen on one computer reaches another, and so does switching back.
    #[test]
    fn the_icon_choice_syncs_both_ways() {
        let collections = json!({ "collections": {}, "order": [] });
        let local = |document| LocalSpaces {
            spaces: document,
            collections: &collections,
            repos: &[],
        };
        let before = spaces(&["work"]);
        let mut chosen = before.clone();
        chosen["spaces"]["work"]["iconSource"] = json!("firstProject:color");
        let key = "spaces/space/iconSource/work".to_string();
        let exists = entry("spaces/space/exists/work", json!(true));
        let mut entries: BTreeMap<String, SyncEntry> = [exists].into_iter().collect();
        let edits = derive_spaces_edits(local(&chosen), Some(local(&before)), &entries);
        assert_eq!(
            edits,
            vec![(key.clone(), Some(json!("firstProject:color")))]
        );

        entries.extend([entry(&key, json!("firstProject:color"))]);
        let applied = apply_spaces_entries(&entries, local(&before), &BTreeSet::new()).spaces;
        assert_eq!(
            applied["spaces"]["work"]["iconSource"],
            json!("firstProject:color")
        );
        // A computer whose copy lacks the choice (it just updated) writes nothing over it.
        assert!(derive_spaces_edits(local(&before), Some(local(&before)), &entries).is_empty());

        let mut back = applied.clone();
        back["spaces"]["work"]["iconSource"] = Value::Null;
        let edits = derive_spaces_edits(local(&back), Some(local(&applied)), &entries);
        assert_eq!(edits, vec![(key.clone(), Some(json!("")))]);
        entries.extend([entry(&key, json!(""))]);
        let applied = apply_spaces_entries(&entries, local(&chosen), &BTreeSet::new()).spaces;
        assert_eq!(applied["spaces"]["work"]["iconSource"], Value::Null);
    }
}
