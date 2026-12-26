//! The Storage page's state: the computers it can show, what each one's scanner sent, where the map
//! is, what is marked, and the review dialog. The calls to gxserver are in rpc.rs.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use ghostex_gx_protocol::storage_component::{
    GhostexSpace, RefusedPath, RemovalMode, ScanNode, ScanProgress, ScanResult, StorageState,
};
use gpui::{Context, FocusHandle, WeakEntity};

use super::treemap::{self, Measure, Tile};
use crate::GhostexGpuiApp;

/// One computer the switcher offers: this one, then each connected one.
#[derive(Clone)]
pub(crate) struct Computer {
    /// `local`, or the remote machine's id.
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) icon: crate::app::window::native_modal_kit::ComputerGlyph,
    pub(crate) target: Option<crate::GpuiRemoteGxserverRequestTarget>,
}

/// Where a computer's scan stands.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum ScanPhase {
    /// Not asked yet.
    #[default]
    Idle,
    Scanning(Option<ScanProgress>),
    Done,
    Failed(String),
    /// The scanner isn't installed there.
    NotInstalled,
}

/// Install on a computer whose scanner is missing.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) enum InstallPhase {
    #[default]
    None,
    /// Asked; gxserver answers with the owner's approval request first.
    Asking,
    /// Waiting for the owner to approve on this computer or the phone.
    Waiting,
    /// Downloading or installing there (`StorageState::phase`).
    Working(String),
    Failed(String),
}

/// What the page knows about one computer.
#[derive(Default)]
pub(crate) struct ComputerData {
    /// `None` until its first answer; `Err` when it didn't answer (an older Ghostex, unreachable).
    pub(crate) state: Option<Result<StorageState, String>>,
    pub(crate) phase: ScanPhase,
    /// Scans by their root, the latest per root: going up into a folder scanned before is instant.
    pub(crate) scans: HashMap<String, Rc<ScanResult>>,
    /// The scan on screen and where in it the map is.
    pub(crate) root: Option<String>,
    pub(crate) crumbs: Vec<usize>,
    pub(crate) space: Option<GhostexSpace>,
    pub(crate) install: InstallPhase,
    /// Marked for removal, by path.
    pub(crate) marks: BTreeMap<String, Mark>,
}

impl ComputerData {
    pub(crate) fn scan(&self) -> Option<&Rc<ScanResult>> {
        self.root.as_ref().and_then(|root| self.scans.get(root))
    }

    pub(crate) fn installed(&self) -> Option<bool> {
        match &self.state {
            Some(Ok(state)) => Some(state.installed),
            _ => None,
        }
    }

    /// The path separator this computer's paths use.
    pub(crate) fn separator(&self) -> char {
        match &self.state {
            Some(Ok(state)) if state.platform == "windows" => '\\',
            _ => '/',
        }
    }

    /// The folder on screen: its node and its path.
    pub(crate) fn view_node(&self) -> Option<(&ScanNode, String)> {
        let scan = self.scan()?;
        let node = treemap::node_at(&scan.tree, &self.crumbs)?;
        Some((node, self.path_of(&self.crumbs)?))
    }

    /// The path of the node at `crumbs` in the scan on screen.
    pub(crate) fn path_of(&self, crumbs: &[usize]) -> Option<String> {
        let scan = self.scan()?;
        let separator = self.separator();
        let mut path = scan.root.trim_end_matches(separator).to_string();
        if path.is_empty() {
            path.push(separator);
        }
        let mut node = &scan.tree;
        for index in crumbs {
            node = node.children.get(*index)?;
            if !path.ends_with(separator) {
                path.push(separator);
            }
            path.push_str(&node.name);
        }
        Some(path)
    }

    /// Whether `path` is marked, or sits inside a marked folder.
    pub(crate) fn covered(&self, path: &str) -> bool {
        let separator = self.separator();
        self.marks.keys().any(|marked| {
            path == marked
                || path
                    .strip_prefix(marked.as_str())
                    .is_some_and(|rest| rest.starts_with(separator))
        })
    }

    /// The marks that count: one inside another marked folder counts once, with its folder.
    pub(crate) fn counted_marks(&self) -> Vec<(&String, &Mark)> {
        let separator = self.separator();
        self.marks
            .iter()
            .filter(|(path, _)| {
                !self.marks.keys().any(|other| {
                    other != *path
                        && path
                            .strip_prefix(other.as_str())
                            .is_some_and(|rest| rest.starts_with(separator))
                })
            })
            .collect()
    }

    /// What the counted marks free.
    pub(crate) fn marked_bytes(&self) -> u64 {
        self.counted_marks()
            .iter()
            .map(|(_, mark)| mark.bytes)
            .sum()
    }
}

/// One marked thing: a folder of the map, a Worth a look finding or a Ghostex space item.
#[derive(Clone, Debug)]
pub(crate) struct Mark {
    pub(crate) title: String,
    pub(crate) detail: String,
    pub(crate) bytes: u64,
    /// A Ghostex space item, removed by gxserver's own rules (a worktree's work saved first).
    pub(crate) space_item: bool,
    /// A worktree among the Ghostex space items: its chat stays, asleep.
    pub(crate) worktree: bool,
    /// A project's Live pages: they do not come back, and have no folder of their own to name.
    pub(crate) live_pages: bool,
    /// When not, `detail` says why; it shows unticked in the review.
    pub(crate) removable: bool,
}

/// Size, Files or Age: what sizes the tiles and what colours them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum MapMetric {
    Size,
    Files,
    Age,
}

impl MapMetric {
    pub(crate) const ALL: [MapMetric; 3] = [MapMetric::Size, MapMetric::Files, MapMetric::Age];

    pub(crate) fn measure(self) -> Measure {
        match self {
            MapMetric::Files => Measure::Files,
            MapMetric::Size | MapMetric::Age => Measure::Bytes,
        }
    }
}

/// One row of the review dialog.
#[derive(Clone, Debug)]
pub(crate) struct ReviewItem {
    pub(crate) path: String,
    pub(crate) mark: Mark,
    pub(crate) checked: bool,
}

/// The review dialog while it is open.
pub(crate) struct Review {
    pub(crate) computer: String,
    pub(crate) items: Vec<ReviewItem>,
    /// Removing now, and how.
    pub(crate) busy: Option<RemovalMode>,
    pub(crate) error: Option<String>,
}

/// The line under the top bar after a removal: what came back and what stayed.
pub(crate) struct Outcome {
    pub(crate) computer: String,
    pub(crate) freed: i64,
    pub(crate) trashed: bool,
    pub(crate) kept: Vec<RefusedPath>,
}

/// The tiles last laid out and what they were laid out for.
#[derive(Clone, PartialEq)]
pub(crate) struct LayoutKey {
    pub(crate) computer: String,
    pub(crate) root: String,
    pub(crate) scanned_at_ms: i64,
    pub(crate) crumbs: Vec<usize>,
    pub(crate) measure: Measure,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

/// The Storage page in the takeover.
pub(crate) struct StoragePage {
    pub(crate) app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,
    pub(crate) computers: Vec<Computer>,
    pub(crate) selected: String,
    pub(crate) data: HashMap<String, ComputerData>,
    pub(crate) metric: MapMetric,
    /// The tile under the pointer, by its index in `tiles`.
    pub(crate) hovered: Option<usize>,
    pub(crate) tiles: Rc<Vec<Tile>>,
    pub(crate) layout_key: Option<LayoutKey>,
    /// The map's bounds as last painted, in window pixels.
    pub(crate) map_bounds: Rc<std::cell::Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The Ghostex space groups opened to list their items.
    pub(crate) open_groups: BTreeSet<String>,
    pub(crate) review: Option<Review>,
    pub(crate) outcome: Option<Outcome>,
    /// Bumped by each new scan request; a poll of an older one stops.
    pub(crate) generation: u64,
    /// Counts the user's moves through the folders, so a scan that finishes after the user went
    /// elsewhere is kept without pulling them back to the folder it was started for.
    pub(crate) moves: u64,
    pub(crate) scan_moves: u64,
}

impl StoragePage {
    pub(crate) fn new(app: WeakEntity<GhostexGpuiApp>, cx: &mut Context<Self>) -> Self {
        Self {
            app,
            focus: cx.focus_handle(),
            computers: Vec::new(),
            selected: "local".to_string(),
            data: HashMap::new(),
            metric: MapMetric::Size,
            hovered: None,
            tiles: Rc::new(Vec::new()),
            layout_key: None,
            map_bounds: Rc::default(),
            open_groups: BTreeSet::new(),
            review: None,
            outcome: None,
            generation: 0,
            moves: 0,
            scan_moves: 0,
        }
    }

    pub(crate) fn current(&self) -> Option<&ComputerData> {
        self.data.get(&self.selected)
    }

    pub(crate) fn current_mut(&mut self) -> &mut ComputerData {
        self.data.entry(self.selected.clone()).or_default()
    }

    /// The computer's name as the page writes it.
    pub(crate) fn computer_name(&self, id: &str) -> String {
        self.computers
            .iter()
            .find(|c| c.id == id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "this computer".to_string())
    }

    /// The computers to show: this one, then each connected computer (not a connection back to
    /// this one), named as in Settings › Devices.
    pub(crate) fn list_computers(&self, cx: &gpui::App) -> Vec<Computer> {
        // A page reads only the gxserver it was opened from (gx_rpc refuses remote targets there).
        #[cfg_attr(ghostex_web, allow(unused_mut))]
        let mut list = vec![Computer {
            id: "local".into(),
            name: crate::host_name::local_computer_name(),
            icon: crate::app::gx_chat::session_directory::machine_icon(
                ghostex_gx_core::LOCAL_MACHINE_ID,
            ),
            target: None,
        }];
        #[cfg(not(ghostex_web))]
        if let Some(app) = self.app.upgrade() {
            let app = app.read(cx);
            let mut remotes: Vec<Computer> = app
                .remote_gxserver_connections
                .iter()
                .filter(|(_, connection)| !connection.this_computer)
                .map(|(id, connection)| Computer {
                    id: id.clone(),
                    name: crate::app::titlebar::account_usage::machine_label(id),
                    icon: crate::app::gx_chat::session_directory::machine_icon(id),
                    target: Some(connection.request_target()),
                })
                .collect();
            remotes.sort_by(|a, b| a.name.cmp(&b.name));
            list.extend(remotes);
        }
        #[cfg(ghostex_web)]
        let _ = cx;
        list
    }

    /// Picks computer `id`: shows what it sent last, and asks it again when it hasn't answered.
    pub(crate) fn select(&mut self, id: String, cx: &mut Context<Self>) {
        if self.selected == id {
            return;
        }
        self.selected = id;
        self.hovered = None;
        self.layout_key = None;
        self.review = None;
        if self.current().is_none_or(|data| data.state.is_none()) {
            self.load(false, cx);
        }
        cx.notify();
    }

    /// Sets the metric (the top bar's Size, Files, Age).
    pub(crate) fn set_metric(&mut self, metric: MapMetric, cx: &mut Context<Self>) {
        if self.metric != metric {
            self.metric = metric;
            self.hovered = None;
            cx.notify();
        }
    }

    /// Opens folder `crumbs` of the scan on screen; one the scanner sent no children for is
    /// scanned on its own (from the scanner's cache, so it is quick).
    pub(crate) fn open(&mut self, crumbs: Vec<usize>, cx: &mut Context<Self>) {
        self.moves += 1;
        let Some(data) = self.current() else {
            return;
        };
        let Some(scan) = data.scan() else {
            return;
        };
        let Some(node) = treemap::node_at(&scan.tree, &crumbs) else {
            return;
        };
        if !node.is_dir {
            return;
        }
        if node.children.is_empty() {
            if let Some(path) = data.path_of(&crumbs) {
                self.scan_root(path, false, cx);
            }
            return;
        }
        let data = self.current_mut();
        data.crumbs = crumbs;
        self.hovered = None;
        cx.notify();
    }

    /// Goes up one folder: inside the scan on screen, else to the scan of its parent folder.
    pub(crate) fn up(&mut self, cx: &mut Context<Self>) -> bool {
        self.moves += 1;
        let data = self.current_mut();
        if data.crumbs.pop().is_some() {
            self.hovered = None;
            cx.notify();
            return true;
        }
        let Some(root) = data.root.clone() else {
            return false;
        };
        let separator = data.separator();
        let trimmed = root.trim_end_matches(separator);
        let Some(cut) = trimmed.rfind(separator) else {
            return false;
        };
        let parent = if cut == 0 {
            separator.to_string()
        } else {
            trimmed[..cut].to_string()
        };
        // A scan of the home folder (or one that holds this one) already drawn: open it there.
        let holding = data
            .scans
            .keys()
            .filter(|scanned| {
                trimmed
                    .strip_prefix(scanned.trim_end_matches(separator))
                    .is_some_and(|rest| rest.starts_with(separator))
            })
            .max_by_key(|scanned| scanned.len())
            .cloned();
        if let Some(holder) = holding {
            let scan = data.scans.get(&holder).cloned();
            data.root = Some(holder);
            data.crumbs = scan
                .and_then(|scan| crumbs_to(&scan, &parent, separator))
                .unwrap_or_default();
            self.hovered = None;
            cx.notify();
            return true;
        }
        self.scan_root(parent, false, cx);
        true
    }

    /// Marks or unmarks a folder of the map.
    pub(crate) fn toggle_tile_mark(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(tile) = self.tiles.get(index).cloned() else {
            return;
        };
        if tile.others.is_some() {
            return;
        }
        let Some(path) = self.current().and_then(|data| data.path_of(&tile.crumbs)) else {
            return;
        };
        let detail = tile_detail(&tile);
        let data = self.current_mut();
        if data.marks.remove(&path).is_none() {
            data.marks.insert(
                path,
                Mark {
                    title: tile.name.clone(),
                    detail,
                    bytes: tile.bytes,
                    space_item: false,
                    worktree: false,
                    live_pages: false,
                    removable: true,
                },
            );
        }
        cx.notify();
    }

    /// Marks or unmarks a path from the panel (a Ghostex space item or a Worth a look finding).
    pub(crate) fn toggle_path_mark(&mut self, path: String, mark: Mark, cx: &mut Context<Self>) {
        let data = self.current_mut();
        if data.marks.remove(&path).is_none() {
            data.marks.insert(path, mark);
        }
        cx.notify();
    }

    /// Opens the review of what is marked on the computer on screen.
    pub(crate) fn open_review(&mut self, cx: &mut Context<Self>) {
        let Some(data) = self.current() else {
            return;
        };
        let items: Vec<ReviewItem> = data
            .counted_marks()
            .into_iter()
            .map(|(path, mark)| ReviewItem {
                path: path.clone(),
                mark: mark.clone(),
                checked: mark.removable,
            })
            .collect();
        if items.is_empty() {
            return;
        }
        self.review = Some(Review {
            computer: self.selected.clone(),
            items,
            busy: None,
            error: None,
        });
        cx.notify();
    }

    /// Lays the map out again when what it shows or its size changed.
    pub(crate) fn tiles_for(&mut self, width: f32, height: f32) -> Rc<Vec<Tile>> {
        let Some(data) = self.data.get(&self.selected) else {
            return Rc::new(Vec::new());
        };
        let (Some(scan), Some(root)) = (data.scan(), data.root.clone()) else {
            return Rc::new(Vec::new());
        };
        let key = LayoutKey {
            computer: self.selected.clone(),
            root,
            scanned_at_ms: scan.scanned_at_ms,
            crumbs: data.crumbs.clone(),
            measure: self.metric.measure(),
            width: width as i32,
            height: height as i32,
        };
        if self.layout_key.as_ref() == Some(&key) {
            return self.tiles.clone();
        }
        let tiles = match treemap::node_at(&scan.tree, &data.crumbs) {
            Some(node) if width > 8.0 && height > 8.0 => treemap::layout(
                node,
                &data.crumbs,
                treemap::Rect::new(0.0, 0.0, width, height),
                key.measure,
                &treemap::LayoutOptions::default(),
            ),
            _ => Vec::new(),
        };
        self.tiles = Rc::new(tiles);
        self.layout_key = Some(key);
        self.hovered = None;
        self.tiles.clone()
    }
}

/// A map folder's line in the review and the panel.
pub(crate) fn tile_detail(tile: &Tile) -> String {
    match tile.reclaim {
        true => "Can be won back · the next build or download makes it again".to_string(),
        false => {
            let kind = match tile.category.as_deref() {
                Some("code") => "Code",
                Some("agentScratch") => "Agent work",
                Some("toolchain") => "Toolchain",
                Some("synced") => "Synced folder",
                Some("git") => "Git data",
                Some("media") => "Media",
                Some("documents") => "Documents",
                Some("cache") => "Cache",
                _ => "Folder",
            };
            format!("{kind} · {}", super::format::files(tile.files))
        }
    }
}

/// The crumbs of `path` inside `scan`, when the scan holds it.
pub(crate) fn crumbs_to(scan: &ScanResult, path: &str, separator: char) -> Option<Vec<usize>> {
    let root = scan.root.trim_end_matches(separator);
    let rest = path.trim_end_matches(separator).strip_prefix(root)?;
    let mut crumbs = Vec::new();
    let mut node = &scan.tree;
    for name in rest.split(separator).filter(|name| !name.is_empty()) {
        let index = node.children.iter().position(|child| child.name == name)?;
        crumbs.push(index);
        node = &node.children[index];
    }
    Some(crumbs)
}
