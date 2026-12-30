//! What the apps show: how many files of which kind and project, the groups with their sizes, so a
//! list has its full height at once, and the files of a group, a part at a time.

use std::collections::HashMap;

use ghostex_paths::agents_folder::AgentsFolderKind;
use rusqlite::ToSql;
use serde_json::{json, Value};

use super::index::{Answer, Index, Item};

/// Files sent with the first answer, and at most per question after it.
const FIRST_ITEMS: usize = 120;
const MOST_ITEMS: usize = 400;
/// Stands among the kinds for what the user took out of the list.
pub(super) const REMOVED: &str = "removed";

/// What the reader wants to see.
#[derive(Clone, Debug, Default)]
pub(super) struct Asked {
    /// Only what Media Gen made; without it, everything else.
    media: bool,
    /// `None`: every kind but working files.
    kind: Option<AgentsFolderKind>,
    /// Only what the user took out of the list, of every kind: asked for as the kind `removed`.
    removed: bool,
    /// Any of these projects; empty: all.
    projects: Vec<String>,
    /// Words in the name, the chat's title or what Media Gen was asked for.
    words: String,
    group: Group,
    sort: Sort,
    /// Turned round: oldest, last letter, smallest first.
    reverse: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Group {
    #[default]
    Day,
    Project,
    Kind,
    None,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Sort {
    #[default]
    Created,
    Name,
    Size,
    Kind,
}

impl Asked {
    pub(super) fn from(params: &Value) -> Self {
        let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
        Self {
            media: params.get("media").and_then(Value::as_bool) == Some(true),
            kind: AgentsFolderKind::from_id(text("kind")),
            removed: text("kind") == REMOVED,
            projects: params
                .get("projects")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .take(200)
                .map(str::to_string)
                .collect(),
            words: text("words").trim().chars().take(200).collect(),
            group: match text("group") {
                "project" => Group::Project,
                "kind" => Group::Kind,
                "none" => Group::None,
                _ => Group::Day,
            },
            sort: match text("sort") {
                "name" => Sort::Name,
                "size" => Sort::Size,
                "kind" => Sort::Kind,
                _ => Sort::Created,
            },
            reverse: params.get("reverse").and_then(Value::as_bool) == Some(true),
        }
    }
}

impl Asked {
    /// Whether it asks for what the user took out of the list.
    pub(super) fn for_removed(&self) -> bool {
        self.removed
    }
}

impl Group {
    /// The group a row is in.
    fn expression(self) -> &'static str {
        match self {
            // The computer's own midnight.
            Self::Day => "date(createdMs / 1000, 'unixepoch', 'localtime')",
            Self::Project => "project",
            Self::Kind => "kind",
            Self::None => "''",
        }
    }
}

impl Asked {
    fn order(&self) -> &'static str {
        match (self.sort, self.reverse) {
            (Sort::Created, false) => "createdMs DESC, id DESC",
            (Sort::Created, true) => "createdMs ASC, id ASC",
            (Sort::Name, false) => "name COLLATE NOCASE ASC, id ASC",
            (Sort::Name, true) => "name COLLATE NOCASE DESC, id DESC",
            (Sort::Size, false) => "bytes DESC, id DESC",
            (Sort::Size, true) => "bytes ASC, id ASC",
            (Sort::Kind, false) => "kind ASC, createdMs DESC, id DESC",
            (Sort::Kind, true) => "kind DESC, createdMs DESC, id DESC",
        }
    }
}

/// Which filters a count leaves out: the counts beside the kinds show what choosing one gives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Without {
    Nothing,
    Kind,
    Projects,
}

/// A condition and the values it needs.
struct Where {
    text: String,
    values: Vec<Box<dyn ToSql>>,
}

impl Where {
    fn of(asked: &Asked, without: Without) -> Self {
        let mut parts = vec![if asked.media {
            "source = 'media'"
        } else {
            "source <> 'media'"
        }
        .to_string()];
        let mut values: Vec<Box<dyn ToSql>> = Vec::new();
        let removed = asked.removed && without != Without::Kind;
        parts.push(format!("removed = {}", u8::from(removed)));
        if without != Without::Kind && !removed {
            match asked.kind {
                Some(kind) => {
                    values.push(Box::new(kind.id()));
                    parts.push(format!("kind = ?{}", values.len()));
                }
                None => parts.push(format!("kind <> '{}'", AgentsFolderKind::WorkingFiles.id())),
            }
        }
        if without != Without::Projects && !asked.projects.is_empty() {
            let mut places = Vec::new();
            for project in &asked.projects {
                values.push(Box::new(project.clone()));
                places.push(format!("?{}", values.len()));
            }
            parts.push(format!("project IN ({})", places.join(",")));
        }
        for word in asked.words.split_whitespace() {
            let word = word
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_");
            values.push(Box::new(format!("%{word}%")));
            let at = values.len();
            parts.push(format!(
                "(name LIKE ?{at} ESCAPE '\\' OR chatTitle LIKE ?{at} ESCAPE '\\' OR prompt LIKE ?{at} ESCAPE '\\')"
            ));
        }
        Self {
            text: parts.join(" AND "),
            values,
        }
    }

    fn and(mut self, condition: impl Fn(usize) -> String, value: Box<dyn ToSql>) -> Self {
        self.values.push(value);
        self.text = format!("{} AND {}", self.text, condition(self.values.len()));
        self
    }

    fn values(&self) -> Vec<&dyn ToSql> {
        self.values.iter().map(AsRef::as_ref).collect()
    }
}

fn counts(index: &Index, group: &str, of: &Where, order: &str) -> Answer<Vec<(String, u64, i64)>> {
    index
        .db
        .prepare_cached(&format!(
            "SELECT {group} AS part, COUNT(*), MAX(createdMs) FROM items WHERE {} GROUP BY part ORDER BY {order}",
            of.text
        ))?
        .query_map(&*of.values(), |row| {
            Ok((
                row.get::<_, Option<String>>(0)?.unwrap_or_default(),
                row.get::<_, i64>(1)? as u64,
                row.get(2)?,
            ))
        })?
        .collect()
}

/// The list's frame and its first files.
pub(super) fn read(index: &Index, asked: &Asked) -> Answer<Value> {
    let all = Where::of(asked, Without::Nothing);
    let order = match (asked.group, asked.sort, asked.reverse) {
        (Group::Day, Sort::Created, true) => "part ASC",
        (Group::Day, ..) => "part DESC",
        // The project worked in last comes first.
        (Group::Project, ..) => "3 DESC",
        (Group::Kind, ..) => "2 DESC",
        (Group::None, ..) => "part",
    };
    let groups = counts(index, asked.group.expression(), &all, order)?;
    let mut items: Vec<Item> = Vec::new();
    for (key, _, _) in &groups {
        if items.len() >= FIRST_ITEMS {
            break;
        }
        items.extend(group_items(
            index,
            asked,
            key,
            0,
            FIRST_ITEMS - items.len(),
        )?);
    }
    let mut kinds: HashMap<String, u64> =
        counts(index, "kind", &Where::of(asked, Without::Kind), "part")?
            .into_iter()
            .map(|(kind, count, _)| (kind, count))
            .collect();
    let removed = Where::of(
        &Asked {
            removed: true,
            ..asked.clone()
        },
        Without::Nothing,
    );
    let removed: u64 = counts(index, "''", &removed, "part")?
        .iter()
        .map(|(_, count, _)| count)
        .sum();
    kinds.insert(REMOVED.to_string(), removed);
    let projects = counts(
        index,
        "project",
        &Where::of(asked, Without::Projects),
        "3 DESC",
    )?;
    let media: i64 = index.db.query_row(
        "SELECT COUNT(*) FROM items WHERE source = 'media' AND removed = 0",
        [],
        |row| row.get(0),
    )?;
    Ok(json!({
        "groups": groups.iter().map(|(key, count, newest)| json!({
            "key": key, "count": count, "newestMs": newest,
        })).collect::<Vec<_>>(),
        "kinds": kinds,
        "projects": projects.iter().map(|(name, count, newest)| json!({
            "name": name, "count": count, "newestMs": newest,
        })).collect::<Vec<_>>(),
        "mediaCount": media,
        "items": items.iter().map(Item::json).collect::<Vec<_>>(),
    }))
}

/// Files `offset` and on of group `key`.
pub(super) fn read_items(
    index: &Index,
    asked: &Asked,
    key: &str,
    offset: usize,
    limit: usize,
) -> Answer<Value> {
    let items = group_items(index, asked, key, offset, limit.min(MOST_ITEMS))?;
    Ok(json!({ "items": items.iter().map(Item::json).collect::<Vec<_>>() }))
}

fn group_items(
    index: &Index,
    asked: &Asked,
    key: &str,
    offset: usize,
    limit: usize,
) -> Answer<Vec<Item>> {
    let group = asked.group.expression();
    let of = Where::of(asked, Without::Nothing)
        .and(|at| format!("{group} = ?{at}"), Box::new(key.to_string()));
    let mut items = index.rows(
        &format!(
            "SELECT * FROM items WHERE {} ORDER BY {} LIMIT {limit} OFFSET {offset}",
            of.text,
            asked.order()
        ),
        &of.values(),
    )?;
    // A project's own file may be gone with its worktree; the folder's files are looked at when
    // the list opens (`folders.rs`).
    for item in &mut items {
        item.gone = item.place != super::index::Place::Folder && !item.path.is_file();
    }
    Ok(items)
}
