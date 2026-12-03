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
    usable.then(|| SavedFrame {
        bounds: Bounds::new(
            point(px(frame.x), px(frame.y)),
            size(px(frame.width), px(frame.height)),
        ),
        display: frame.display,
    })
}

fn frame_from(saved: SavedFrame) -> Frame {
    Frame {
        x: f32::from(saved.bounds.origin.x),
        y: f32::from(saved.bounds.origin.y),
        width: f32::from(saved.bounds.size.width),
        height: f32::from(saved.bounds.size.height),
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
