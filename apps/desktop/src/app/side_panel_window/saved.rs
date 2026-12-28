//! What the side panel's own window keeps between runs, in `gpui-side-panel-windows.json`: per
//! project whether its panel is out, the window's frame and its Keep on Top.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use gpui::{Bounds, Pixels, point, px, size};
use serde::{Deserialize, Serialize};

use crate::app::helpers::ghostex_state_root;

/// How many projects keep a record; the ones changed longest ago go first (never one that is out).
const MAX_SAVED_PROJECTS: usize = 200;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Frame {
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    #[serde(default)]
    display: Option<u64>,
}

/// A frame as GPUI reports it (`Window::bounds`) and the display it is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SavedFrame {
    pub(super) bounds: Bounds<Pixels>,
    pub(super) display: Option<u64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ProjectRecord {
    out: bool,
    pinned: bool,
    frame: Option<Frame>,
    at: u64,
}

#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct SavedState {
    /// By project id.
    projects: BTreeMap<String, ProjectRecord>,
    /// The window of a project's popped-out browser tabs (tab_window.rs), by project id.
    tab_windows: BTreeMap<String, TabWindowRecord>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct TabWindowRecord {
    pinned: bool,
    frame: Option<Frame>,
    at: u64,
}

/// A project's tab window, as the window code reads it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SavedTabWindow {
    pub(super) pinned: bool,
    pub(super) frame: Option<SavedFrame>,
}

/// A project's side panel window, as the window code reads it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct SavedProject {
    pub(super) out: bool,
    pub(super) pinned: bool,
    pub(super) frame: Option<SavedFrame>,
}

fn path() -> PathBuf {
    ghostex_state_root().join("gpui-side-panel-windows.json")
}

fn read() -> SavedState {
    fs::read_to_string(path())
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn write(state: &SavedState) {
    let path = path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(text) = serde_json::to_string(state) {
        let _ = fs::write(path, text);
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or_default()
}

fn frame_saved(frame: Frame) -> Option<SavedFrame> {
    let usable =
        frame.width >= 1.0 && frame.height >= 1.0 && frame.x.is_finite() && frame.y.is_finite();
    // Saved in the display's points, so the window stays put when the app's zoom changes.
    let ours = |length: f32| px(crate::app::app_zoom::from_system_points(length.into()));
    usable.then(|| SavedFrame {
        bounds: Bounds::new(
            point(ours(frame.x), ours(frame.y)),
            size(ours(frame.width), ours(frame.height)),
        ),
        display: frame.display,
    })
}

fn frame_from(saved: SavedFrame) -> Frame {
    Frame {
        x: crate::app::app_zoom::system_points(f32::from(saved.bounds.origin.x)) as f32,
        y: crate::app::app_zoom::system_points(f32::from(saved.bounds.origin.y)) as f32,
        width: crate::app::app_zoom::system_points(f32::from(saved.bounds.size.width)) as f32,
        height: crate::app::app_zoom::system_points(f32::from(saved.bounds.size.height)) as f32,
        display: saved.display,
    }
}

/// The projects whose side panel is in its own window.
pub(super) fn projects_out() -> Vec<String> {
    read()
        .projects
        .into_iter()
        .filter(|(_, record)| record.out)
        .map(|(project, _)| project)
        .collect()
}

pub(super) fn project(project_id: &str) -> SavedProject {
    let state = read();
    state
        .projects
        .get(project_id)
        .map(|record| SavedProject {
            out: record.out,
            pinned: record.pinned,
            frame: record.frame.and_then(frame_saved),
        })
        .unwrap_or_default()
}

/// Changes `project_id`'s record (made when missing) and writes the file when it changed.
pub(super) fn update_project(project_id: &str, change: impl FnOnce(&mut SavedProject)) {
    let mut state = read();
    let record = state.projects.entry(project_id.to_string()).or_default();
    let mut project = SavedProject {
        out: record.out,
        pinned: record.pinned,
        frame: record.frame.and_then(frame_saved),
    };
    change(&mut project);
    let frame = project.frame.map(frame_from);
    if record.out == project.out
        && record.pinned == project.pinned
        && record.frame == frame
        && record.at != 0
    {
        return;
    }
    *record = ProjectRecord {
        out: project.out,
        pinned: project.pinned,
        frame,
        at: now_ms(),
    };
    trim(&mut state);
    write(&state);
}

pub(super) fn tab_window(project_id: &str) -> SavedTabWindow {
    read()
        .tab_windows
        .get(project_id)
        .map(|record| SavedTabWindow {
            pinned: record.pinned,
            frame: record.frame.and_then(frame_saved),
        })
        .unwrap_or_default()
}

/// Changes `project_id`'s tab window record (made when missing) and writes the file when it
/// changed.
pub(super) fn update_tab_window(project_id: &str, change: impl FnOnce(&mut SavedTabWindow)) {
    let mut state = read();
    let record = state.tab_windows.entry(project_id.to_string()).or_default();
    let mut saved = SavedTabWindow {
        pinned: record.pinned,
        frame: record.frame.and_then(frame_saved),
    };
    change(&mut saved);
    let frame = saved.frame.map(frame_from);
    if record.pinned == saved.pinned && record.frame == frame && record.at != 0 {
        return;
    }
    *record = TabWindowRecord {
        pinned: saved.pinned,
        frame,
        at: now_ms(),
    };
    if state.tab_windows.len() > MAX_SAVED_PROJECTS {
        let mut by_age = state
            .tab_windows
            .iter()
            .map(|(project, record)| (record.at, project.clone()))
            .collect::<Vec<_>>();
        by_age.sort();
        let excess = state.tab_windows.len() - MAX_SAVED_PROJECTS;
        for (_, project) in by_age.into_iter().take(excess) {
            state.tab_windows.remove(&project);
        }
    }
    write(&state);
}

fn trim(state: &mut SavedState) {
    if state.projects.len() <= MAX_SAVED_PROJECTS {
        return;
    }
    let mut by_age = state
        .projects
        .iter()
        .filter(|(_, record)| !record.out)
        .map(|(project, record)| (record.at, project.clone()))
        .collect::<Vec<_>>();
    by_age.sort();
    let excess = state.projects.len() - MAX_SAVED_PROJECTS;
    for (_, project) in by_age.into_iter().take(excess) {
        state.projects.remove(&project);
    }
}
