//! The files of every computer in one order, group by group, loaded a part at a time. How many
//! there are is known from the first answer, so the list has its full height at once.

use std::cmp::Ordering;
use std::rc::Rc;

use serde_json::{Value, json};

/// Files asked for at a time.
pub(super) const PART: usize = 120;
/// The most a computer answers with.
const MOST: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Item {
    pub(super) id: i64,
    /// Its place in the page's `computers`.
    pub(super) on: usize,
    pub(super) path: String,
    /// `folder`, `project` or `elsewhere` (server/src/library/index.rs).
    pub(super) place: String,
    pub(super) kind: String,
    pub(super) name: String,
    pub(super) project: String,
    pub(super) project_id: Option<String>,
    pub(super) bytes: u64,
    pub(super) created_ms: i64,
    pub(super) modified_ms: i64,
    pub(super) source: String,
    pub(super) origin: Option<String>,
    pub(super) session_id: Option<String>,
    /// The Live page it is a copy of, while that is still there.
    pub(super) page_id: Option<String>,
    pub(super) media_id: Option<String>,
    pub(super) gone: bool,
}

impl Item {
    pub(super) fn read(on: usize, row: &Value) -> Option<Self> {
        let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
        let some = |key: &str| row[key].as_str().map(str::to_string);
        Some(Self {
            id: row["id"].as_i64()?,
            on,
            path: text("path"),
            place: text("place"),
            kind: text("kind"),
            name: text("name"),
            project: text("project"),
            project_id: some("projectId"),
            bytes: row["bytes"].as_u64().unwrap_or(0),
            created_ms: row["createdMs"].as_i64().unwrap_or(0),
            modified_ms: row["modifiedMs"].as_i64().unwrap_or(0),
            source: text("source"),
            origin: some("origin"),
            session_id: some("sessionId"),
            page_id: some("pageId").filter(|_| row["pageOpen"] == Value::Bool(true)),
            media_id: some("mediaId"),
            gone: row["gone"] == Value::Bool(true),
        })
    }

    /// Whether it lies in the Agents folder, where it may be renamed and deleted.
    pub(super) fn is_in_folder(&self) -> bool {
        self.place == "folder"
    }

    pub(super) fn ending(&self) -> &str {
        self.name.rsplit_once('.').map_or("", |(_, ending)| ending)
    }

    /// Formats GPUI's picture gallery can decode (`gpui::ImageFormat`). Others (such as
    /// `.excalidraw`, `.avif`, `.heic`) open through the file viewer instead.
    pub(super) fn is_picture(&self) -> bool {
        matches!(
            self.ending().to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "ico"
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Sort {
    #[default]
    Created,
    Name,
    Size,
    Kind,
}

impl Sort {
    pub(super) const ALL: [Self; 4] = [Self::Created, Self::Name, Self::Size, Self::Kind];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Name => "name",
            Self::Size => "size",
            Self::Kind => "kind",
        }
    }

    pub(super) fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|sort| sort.id() == id)
            .unwrap_or_default()
    }
}

/// The order the computers answer in (server/src/library/listing.rs), across them.
pub(super) fn order(a: &Item, b: &Item, sort: Sort, reverse: bool) -> Ordering {
    let newest = || b.created_ms.cmp(&a.created_ms);
    let turned = |order: Ordering| if reverse { order.reverse() } else { order };
    let letters = |item: &Item| item.name.to_ascii_lowercase();
    match sort {
        Sort::Created => turned(newest()),
        Sort::Name => turned(letters(a).cmp(&letters(b))),
        Sort::Size => turned(b.bytes.cmp(&a.bytes)),
        Sort::Kind => turned(a.kind.cmp(&b.kind)).then_with(newest),
    }
    .then_with(|| a.on.cmp(&b.on))
}

/// What one computer has of a group.
pub(super) struct Part {
    pub(super) on: usize,
    pub(super) newest_ms: i64,
    pub(super) items: Vec<Option<Rc<Item>>>,
}

pub(super) struct Group {
    pub(super) key: String,
    pub(super) parts: Vec<Part>,
    /// With several computers: the place of each file known so far, in one order.
    merged: Vec<(usize, usize)>,
    /// What stood there before the last answer, shown until the new ones are here.
    before: Vec<Option<Rc<Item>>>,
}

/// A part to ask a computer for.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Wanted {
    pub(super) key: String,
    pub(super) on: usize,
    pub(super) offset: usize,
    pub(super) limit: usize,
}

impl Group {
    pub(super) fn count(&self) -> usize {
        self.parts.iter().map(|part| part.items.len()).sum()
    }

    pub(super) fn newest_ms(&self) -> i64 {
        self.parts
            .iter()
            .map(|part| part.newest_ms)
            .max()
            .unwrap_or(0)
    }

    fn known(&self, at: usize) -> Option<&Rc<Item>> {
        match self.parts.as_slice() {
            [only] => only.items.get(at)?.as_ref(),
            parts => {
                let (part, at) = self.merged.get(at)?;
                parts[*part].items[*at].as_ref()
            }
        }
    }

    pub(super) fn item(&self, at: usize) -> Option<Rc<Item>> {
        self.known(at)
            .or_else(|| self.before.get(at)?.as_ref())
            .cloned()
    }

    /// Puts the parts in one order, as far as every computer's next file is known.
    pub(super) fn merge(&mut self, sort: Sort, reverse: bool) {
        if self.parts.len() < 2 {
            return;
        }
        let mut heads = vec![0; self.parts.len()];
        self.merged.clear();
        loop {
            let mut first: Option<(usize, &Rc<Item>)> = None;
            for (at, part) in self.parts.iter().enumerate() {
                match part.items.get(heads[at]) {
                    // This computer has no more.
                    None => {}
                    // It has, and nobody knows yet where it belongs.
                    Some(None) => return,
                    Some(Some(item)) => {
                        if first.is_none_or(|(_, least)| {
                            order(item, least, sort, reverse) == Ordering::Less
                        }) {
                            first = Some((at, item));
                        }
                    }
                }
            }
            let Some((at, _)) = first else {
                return;
            };
            self.merged.push((at, heads[at]));
            heads[at] += 1;
        }
    }

    /// What has to come before the files `from..to` can be shown.
    pub(super) fn missing(&self, from: usize, to: usize) -> Vec<Wanted> {
        let to = to.min(self.count());
        let Some(first) = (from..to).find(|at| self.known(*at).is_none()) else {
            return Vec::new();
        };
        let wanted = |part: &Part, offset: usize, limit: usize| Wanted {
            key: self.key.clone(),
            on: part.on,
            offset,
            limit,
        };
        if let [only] = self.parts.as_slice() {
            return vec![wanted(only, first / PART * PART, PART)];
        }
        let short = (to - self.merged.len().min(to)).clamp(PART, MOST);
        self.parts
            .iter()
            .filter_map(|part| {
                let next = part.items.iter().position(Option::is_none)?;
                Some(wanted(part, next, short))
            })
            .collect()
    }

    pub(super) fn take(&mut self, on: usize, offset: usize, items: Vec<Item>) {
        let Some(part) = self.parts.iter_mut().find(|part| part.on == on) else {
            return;
        };
        for (at, item) in items.into_iter().enumerate() {
            if let Some(place) = part.items.get_mut(offset + at) {
                *place = Some(Rc::new(item));
            }
        }
    }
}

/// How the groups follow each other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum GroupBy {
    #[default]
    Day,
    Project,
    Kind,
    Nothing,
}

impl GroupBy {
    pub(super) const ALL: [Self; 4] = [Self::Day, Self::Project, Self::Kind, Self::Nothing];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Project => "project",
            Self::Kind => "kind",
            Self::Nothing => "none",
        }
    }

    pub(super) fn from_id(id: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|by| by.id() == id)
            .unwrap_or_default()
    }
}

/// The groups of all answers, each computer's by its place in `computers`. A part that is as it
/// was keeps its files, unless `anew`.
pub(super) fn gather(
    answers: &[(usize, &Value)],
    old: Vec<Group>,
    by: GroupBy,
    sort: Sort,
    reverse: bool,
    anew: bool,
) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for (on, answer) in answers {
        let rows = answer["groups"].as_array().into_iter().flatten();
        for row in rows {
            let key = row["key"].as_str().unwrap_or_default();
            let part = Part {
                on: *on,
                newest_ms: row["newestMs"].as_i64().unwrap_or(0),
                items: vec![None; row["count"].as_u64().unwrap_or(0) as usize],
            };
            match groups.iter_mut().find(|group| group.key == key) {
                Some(group) => group.parts.push(part),
                None => groups.push(Group {
                    key: key.to_string(),
                    parts: vec![part],
                    merged: Vec::new(),
                    before: Vec::new(),
                }),
            }
        }
    }
    for old in old {
        let Some(group) = groups.iter_mut().find(|group| group.key == old.key) else {
            continue;
        };
        group.before = (0..old.count().min(2 * PART))
            .map(|at| old.item(at))
            .collect();
        if anew {
            continue;
        }
        for was in old.parts {
            let same = group.parts.iter_mut().find(|part| {
                (part.on, part.newest_ms, part.items.len())
                    == (was.on, was.newest_ms, was.items.len())
            });
            if let Some(part) = same {
                part.items = was.items;
            }
        }
    }
    for (on, answer) in answers {
        // The first files, in the order of the answer's own groups.
        let mut rows = (answer["items"].as_array().into_iter().flatten())
            .filter_map(|row| Item::read(*on, row));
        for row in answer["groups"].as_array().into_iter().flatten() {
            let key = row["key"].as_str().unwrap_or_default();
            let count = row["count"].as_u64().unwrap_or(0) as usize;
            let first: Vec<Item> = rows.by_ref().take(count).collect();
            if first.is_empty() {
                break;
            }
            if let Some(group) = groups.iter_mut().find(|group| group.key == key) {
                group.take(*on, 0, first);
            }
        }
    }
    match by {
        // 2026-12-30 sorts as it reads.
        GroupBy::Day if sort == Sort::Created && reverse => {
            groups.sort_by(|a, b| a.key.cmp(&b.key));
        }
        GroupBy::Day => groups.sort_by(|a, b| b.key.cmp(&a.key)),
        GroupBy::Project => groups.sort_by_key(|group| std::cmp::Reverse(group.newest_ms())),
        GroupBy::Kind => groups.sort_by_key(|group| std::cmp::Reverse(group.count())),
        GroupBy::Nothing => {}
    }
    for group in &mut groups {
        group.merge(sort, reverse);
    }
    groups
}

/// The filters of a question, as `readLibrary` takes them.
pub(super) fn question(
    media: bool,
    kind: Option<&str>,
    project: Option<&str>,
    words: &str,
    by: GroupBy,
    sort: Sort,
    reverse: bool,
) -> Value {
    json!({
        "media": media,
        "kind": kind,
        "projects": project.into_iter().collect::<Vec<_>>(),
        "words": words,
        "group": by.id(),
        "sort": sort.id(),
        "reverse": reverse,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: i64, at: i64) -> Value {
        json!({ "id": id, "name": format!("{id}.png"), "createdMs": at })
    }

    fn answer(count: u64, items: Vec<Value>) -> Value {
        json!({
            "groups": [{ "key": "2026-12-30", "count": count, "newestMs": 9 }],
            "items": items,
        })
    }

    fn shown(group: &Group) -> Vec<Option<(usize, i64)>> {
        (0..group.count())
            .map(|at| group.item(at).map(|item| (item.on, item.id)))
            .collect()
    }

    #[test]
    fn files_of_two_computers_stand_in_one_order_as_far_as_both_are_known() {
        let here = answer(3, vec![row(1, 9), row(2, 5)]);
        let there = answer(2, vec![row(7, 8), row(8, 1)]);
        let answers = [(0, &here), (1, &there)];
        let mut groups = gather(
            &answers,
            Vec::new(),
            GroupBy::Day,
            Sort::Created,
            false,
            false,
        );
        // This computer's third file may come before the other one's last.
        let known = vec![Some((0, 1)), Some((1, 7)), Some((0, 2)), None, None];
        assert_eq!(shown(&groups[0]), known);
        let wanted = groups[0].missing(0, 5);
        assert_eq!(wanted.len(), 1);
        assert_eq!((wanted[0].on, wanted[0].offset), (0, 2));

        groups[0].take(0, 2, vec![Item::read(0, &row(3, 4)).unwrap()]);
        groups[0].merge(Sort::Created, false);
        assert_eq!(shown(&groups[0])[3..], [Some((0, 3)), Some((1, 8))]);
        assert!(groups[0].missing(0, 5).is_empty());
    }

    #[test]
    fn one_computers_list_is_asked_for_where_the_reader_is() {
        let here = answer(20_000, vec![row(1, 9)]);
        let groups = gather(
            &[(0, &here)],
            Vec::new(),
            GroupBy::Nothing,
            Sort::Created,
            false,
            false,
        );
        let wanted = groups[0].missing(15_010, 15_040);
        assert_eq!((wanted.len(), wanted[0].offset), (1, 15_000));
    }

    #[test]
    fn a_new_file_leaves_the_others_in_sight_until_they_came_again() {
        let first = answer(2, vec![row(1, 9), row(2, 5)]);
        let old = gather(
            &[(0, &first)],
            Vec::new(),
            GroupBy::Day,
            Sort::Created,
            false,
            false,
        );
        let now = answer(3, vec![row(3, 10)]);
        let groups = gather(&[(0, &now)], old, GroupBy::Day, Sort::Created, false, false);
        assert_eq!(shown(&groups[0])[0], Some((0, 3)));
        assert!(groups[0].item(1).is_some());
        assert_eq!(groups[0].missing(0, 3).len(), 1);
    }
}
