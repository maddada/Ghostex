//! What is selected on the page: a click with Cmd (macOS) or Ctrl, or a tick in the panel, adds a
//! folder or takes it out; Shift takes a stretch of a panel list; Escape clears. Selecting removes
//! nothing: only the review does (review.rs).
//!
//! CDXC:Storage 2026-12-27 DECISION:
//! User: "the ux for storage is a bit weird i just want right click to pick something pls i dont like those keys at the bottom like m for mark and i dont know what / make it more normal.. it's cmd/ctrl click for mark like any other app". So no letter key does anything here, the row of keys is gone, right click has everything (menu.rs), and the page says "select", never "mark". This supersedes the "Review N marked" button and the "marking" of the 2026-12-16 decision in mod.rs; what the review checks and asks stays as it was.
//!
//! CDXC:Storage 2026-12-27 WHY:
//! A plain click on a folder of the map goes into it, as before, and never selects: the map is for
//! going down through folders, and a click that replaced the selection would lose what was picked
//! in other folders on the way. There is no Select all: on this page "all" is the home folder.

use gpui::{Context, Modifiers};

use super::model::{ComputerData, Pick, StoragePage, tile_detail};
use super::treemap::Tile;

impl ComputerData {
    /// Whether `path` sits inside the folder `holder`.
    fn inside(&self, path: &str, holder: &str) -> bool {
        path.strip_prefix(holder)
            .is_some_and(|rest| rest.starts_with(self.separator()))
    }

    /// Whether `path` is selected, or sits inside a selected folder.
    pub(super) fn covered(&self, path: &str) -> bool {
        self.picks
            .keys()
            .any(|picked| path == picked || self.inside(path, picked))
    }

    /// The selection to act on: a thing inside a selected folder goes with that folder.
    pub(super) fn counted_picks(&self) -> Vec<(&String, &Pick)> {
        self.picks
            .iter()
            .filter(|(path, _)| !self.picks.keys().any(|other| self.inside(path, other)))
            .collect()
    }

    pub(super) fn picked_bytes(&self) -> u64 {
        self.counted_picks()
            .iter()
            .map(|(_, pick)| pick.bytes)
            .sum()
    }

    /// The scan `path` was found in: the one on screen when it holds it, else the widest that does.
    pub(super) fn scanned_root_of(&self, path: &str) -> Option<String> {
        let separator = self.separator();
        let holds = |root: &&String| self.inside(path, root.trim_end_matches(separator));
        (self.root.as_ref().filter(holds))
            .or_else(|| {
                self.scans
                    .keys()
                    .filter(holds)
                    .min_by_key(|root| root.len())
            })
            .cloned()
    }

    /// Selects `path`. What was selected inside it is part of it now.
    fn select(&mut self, path: String, pick: Pick) {
        if self.covered(&path) {
            return;
        }
        let within: Vec<String> = self
            .picks
            .keys()
            .filter(|picked| self.inside(picked, &path))
            .cloned()
            .collect();
        for path in within {
            self.picks.remove(&path);
        }
        self.picks.insert(path, pick);
    }

    /// Takes out `path`, with the selected folder that holds it when it is selected through one.
    fn deselect(&mut self, path: &str) {
        let holders: Vec<String> = self
            .picks
            .keys()
            .filter(|picked| path == picked.as_str() || self.inside(path, picked))
            .cloned()
            .collect();
        for holder in holders {
            self.picks.remove(&holder);
        }
    }
}

/// The path and the pick of a folder or file of the map; none for the folded tail of a folder.
pub(super) fn tile_pick(data: &ComputerData, tile: &Tile) -> Option<(String, Pick)> {
    if tile.others.is_some() {
        return None;
    }
    Some((
        data.path_of(&tile.crumbs)?,
        Pick {
            title: tile.name.clone(),
            detail: tile_detail(tile),
            bytes: tile.bytes,
            space_item: false,
            worktree: false,
            live_pages: false,
            removable: true,
        },
    ))
}

impl StoragePage {
    /// Adds `path` to the selection, or takes it out.
    pub(super) fn toggle(&mut self, path: String, pick: Pick, cx: &mut Context<Self>) {
        if !pick.removable {
            return;
        }
        self.anchor = Some(path.clone());
        let data = self.current_mut();
        if data.covered(&path) {
            data.deselect(&path);
        } else {
            data.select(path, pick);
        }
        cx.notify();
    }

    pub(super) fn toggle_tile(&mut self, index: usize, cx: &mut Context<Self>) {
        let picked = (self.current().zip(self.tiles.get(index)))
            .and_then(|(data, tile)| tile_pick(data, tile));
        if let Some((path, pick)) = picked {
            self.toggle(path, pick, cx);
        }
    }

    /// A click on row `path` of a panel list, whose rows are `list` from top to bottom: with Shift
    /// it selects everything from the row clicked before to this one.
    pub(super) fn press_row(
        &mut self,
        path: &str,
        list: &[(String, Pick)],
        modifiers: Modifiers,
        cx: &mut Context<Self>,
    ) {
        let at = |path: &str| list.iter().position(|(row, _)| row == path);
        let Some(here) = at(path) else {
            return;
        };
        match self.anchor.as_deref().and_then(at) {
            Some(from) if modifiers.shift => {
                let data = self.current_mut();
                for (path, pick) in &list[from.min(here)..=from.max(here)] {
                    if pick.removable {
                        data.select(path.clone(), pick.clone());
                    }
                }
                cx.notify();
            }
            _ => self.toggle(path.to_string(), list[here].1.clone(), cx),
        }
    }

    /// Clears the selection; whether there was one.
    pub(super) fn clear_selection(&mut self, cx: &mut Context<Self>) -> bool {
        self.anchor = None;
        let had = self.current().is_some_and(|data| !data.picks.is_empty());
        if had {
            self.current_mut().picks.clear();
            cx.notify();
        }
        had
    }

    /// The whole selection of the computer on screen.
    pub(super) fn selection(&self) -> Vec<(String, Pick)> {
        self.current()
            .map(ComputerData::counted_picks)
            .into_iter()
            .flatten()
            .map(|(path, pick)| (path.clone(), pick.clone()))
            .collect()
    }
}
