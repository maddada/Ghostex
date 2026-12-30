//! Sidebar extensions' panels as the renderers draw them: which modes and sections the sidebar
//! shows, which blocks a tab shows, when a map becomes an indented tree, the small Markdown
//! subset of a text block, which project a `project` item names, and which built-in actions the
//! user granted. The panels themselves come from gxserver (`extensionPanels`, kept as this
//! computer's side state); the desktop draws them in `native_sidebar/extension_panel/`, and the
//! same rules serve its side panel view.
//!
//! SEE-ALSO: packages/gx-protocol/src/extension_panel.rs (the document), server/src/extensions/
//! panel.rs (gxserver's checks).

use std::collections::BTreeMap;

use ghostex_gx_protocol::extension_panel::{
    ExtensionPanelEntry, ExtensionPanels, PanelAction, PanelBadgeMark, PanelBlock, PanelBlockBody,
    PanelDocument, SidePanelScope, SidebarSectionPlace,
};

use super::inputs::{ExtensionDock, SidebarMode};

/// Narrower than this (in points), a map is drawn as an indented tree instead of group cards.
pub const MAP_TREE_BELOW_WIDTH: f32 = 340.0;
/// A text block shows at most this many lines in the sidebar; the rest is behind "Show more".
pub const TEXT_PREVIEW_LINES: usize = 12;

/// The sidebar's part: one button per extension mode, the mode on screen, and the sections.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ExtensionSidebarView {
    pub modes: Vec<ExtensionModeButton>,
    pub active: Option<ExtensionSurfaceView>,
    pub sections_top: Vec<ExtensionSectionView>,
    pub sections_bottom: Vec<ExtensionSectionView>,
    /// The panel below the Projects list, while the user moved an extension there.
    pub dock: Option<ExtensionDockView>,
}

/// The split sidebar's lower part (`ExtensionDock`): the extension it shows, a button for each
/// extension moved there (the title's switcher), and its height and fold.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionDockView {
    /// One per docked extension, in the order they were moved down; `selected` on the one shown.
    pub buttons: Vec<ExtensionModeButton>,
    pub active: ExtensionSurfaceView,
    /// Points before zoom, title included.
    pub height: f32,
    pub folded: bool,
}

/// The panel's height before the user drags its line, in points before zoom.
pub const EXTENSION_DOCK_DEFAULT_HEIGHT: f32 = 280.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionModeButton {
    pub extension_id: String,
    pub title: String,
    /// The icon gxserver serves (`/ext/<id>/<icon>`).
    pub icon: Option<String>,
    pub selected: bool,
    /// It is a page that fills the sidebar, so it can't sit below the Projects list.
    pub fills_sidebar: bool,
    /// What the panel asks the button to show; `None` while its mode is on screen, where the
    /// button is the way back to Ghostex's own list.
    pub badge: Option<ExtensionModeBadge>,
}

/// How many extensions' sidebars keep a button of their own in the top row; the others are behind
/// its three dots.
pub const EXTENSION_MODES_IN_ROW: usize = 2;

/// The most buttons the extensions' sidebars take in the top row: their own, and the three dots.
pub fn extension_mode_buttons_at_most(modes: usize) -> usize {
    modes.min(EXTENSION_MODES_IN_ROW + 1)
}

/// How the top row shares its place out between the extensions' sidebars.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionModeRow {
    /// One button each.
    pub own: Vec<ExtensionModeButton>,
    /// The ones behind the three dots, empty while each has its own button.
    pub behind_dots: Vec<ExtensionModeButton>,
}

impl ExtensionModeRow {
    /// `room` is how many buttons the row can hold for them. Which sidebar is on plays no part, so
    /// a press never moves a button.
    ///
    /// CDXC:Extensions 2026-12-30 DECISION:
    /// User (Q3759, picked an icon each): every custom sidebar has its icon in the top row, and from the third one on they go behind three dots. "let him pick the icon for his custom sidebar but basically the icon is a toggle it should change to show ghostex icon there to indicate click that to go to default sidebar". So the button of the sidebar that is on, the three dots included, shows the Ghostex icon in place of the back arrow it had, and a press on it brings Ghostex's own list back. In a row too narrow for them, more go behind the dots.
    pub fn new(mut modes: Vec<ExtensionModeButton>, room: usize) -> Self {
        let own = if modes.len() <= room.clamp(1, EXTENSION_MODES_IN_ROW) {
            modes.len()
        } else {
            room.saturating_sub(1).min(EXTENSION_MODES_IN_ROW)
        };
        let behind_dots = modes.split_off(own);
        Self {
            own: modes,
            behind_dots,
        }
    }

    /// How many buttons this draws.
    pub fn buttons(&self) -> usize {
        self.own.len() + usize::from(!self.behind_dots.is_empty())
    }

    /// The sidebar behind the dots that is on.
    pub fn on_behind_dots(&self) -> Option<&ExtensionModeButton> {
        self.behind_dots.iter().find(|mode| mode.selected)
    }

    /// What the dots say for the sidebars behind them: something there needs attention.
    pub fn dots_badge(&self) -> Option<ExtensionModeBadge> {
        let mut badges = self
            .behind_dots
            .iter()
            .filter_map(|mode| mode.badge.as_ref());
        let first = badges.next()?;
        Some(ExtensionModeBadge {
            mark: PanelBadgeMark::Dot,
            urgent: first.urgent || badges.any(|badge| badge.urgent),
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionModeBadge {
    pub mark: PanelBadgeMark,
    pub urgent: bool,
}

/// A whole document as one surface draws it: a sidebar mode or a side panel view.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionSurfaceView {
    pub extension_id: String,
    pub title: String,
    pub icon: Option<String>,
    /// `<projectId>:<sessionId>` for a per-session side panel.
    pub session: Option<String>,
    pub revision: u64,
    /// Full-height custom sidebar HTML page (`sidebar.page` in the manifest), when this sidebar
    /// mode replaces the entire sidebar below the top row with a transparent web page.
    pub page: Option<String>,
    pub tabs: Vec<ExtensionTabView>,
    pub blocks: Vec<ExtensionBlockView>,
    pub granted_permissions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtensionTabView {
    pub id: String,
    pub title: String,
    pub icon: Option<String>,
    pub selected: bool,
}

/// One block of a section in the Projects list.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionSectionView {
    pub extension_id: String,
    pub extension_title: String,
    pub revision: u64,
    pub block: ExtensionBlockView,
    pub granted_permissions: Vec<String>,
}

/// A block and how it is laid out where it is drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionBlockView {
    pub block: PanelBlock,
    /// For a map: an indented tree rather than group cards.
    pub map_as_tree: bool,
    /// For a text block: its lines, at most [`TEXT_PREVIEW_LINES`] unless `text_expanded`.
    pub text_lines: Vec<TextLine>,
    /// The text block has more lines than it shows.
    pub text_truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextLineKind {
    Paragraph,
    Bullet,
    Numbered(u32),
    /// An empty line between paragraphs.
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextLine {
    pub kind: TextLineKind,
    pub spans: Vec<TextSpan>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextSpan {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub link: Option<String>,
}

/// What a surface remembers between frames: the tab each surface shows and the text blocks the
/// user expanded, by `<extension>|<surface>`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExtensionPanelUiState {
    pub selected_tabs: BTreeMap<String, String>,
    pub expanded_texts: std::collections::BTreeSet<String>,
    /// Blocks whose fold the user flipped from how the panel starts it (`folded`), by
    /// `<extension>|<surface>|<block>`.
    pub flipped_folds: std::collections::BTreeSet<String>,
    /// `rows` and `checklist` blocks whose items past `show` the user opened, by the same key.
    pub expanded_lists: std::collections::BTreeSet<String>,
}

impl ExtensionPanelUiState {
    pub fn surface_key(extension_id: &str, surface: &str) -> String {
        format!("{extension_id}|{surface}")
    }
}

/// The sidebar's extension modes and sections, for the drawn mode and width.
pub fn extension_sidebar_view(
    panels: Option<&ExtensionPanels>,
    mode: &SidebarMode,
    dock: &ExtensionDock,
    ui: &ExtensionPanelUiState,
    width: f32,
) -> ExtensionSidebarView {
    let mut view = ExtensionSidebarView::default();
    let Some(panels) = panels else {
        return view;
    };
    let mut modes = Vec::new();
    let mut docked: Vec<ExtensionModeButton> = Vec::new();
    for (id, entry) in &panels.0 {
        let Some(sidebar) = &entry.sidebar else {
            continue;
        };
        if let Some(mode_entry) = &sidebar.mode {
            // A docked extension sits below the Projects list instead of a button at the top;
            // never both.
            let is_docked = extension_is_docked(Some(panels), dock, id);
            let selected = !is_docked && mode.extension_id() == Some(id.as_str());
            let button = ExtensionModeButton {
                extension_id: id.clone(),
                title: mode_entry.title.clone(),
                icon: mode_entry.icon.clone().or_else(|| entry.icon.clone()),
                selected,
                fills_sidebar: sidebar.page.is_some(),
                badge: sidebar
                    .document
                    .badge
                    .as_ref()
                    .filter(|_| !selected)
                    .and_then(|badge| {
                        Some(ExtensionModeBadge {
                            mark: badge.mark()?,
                            urgent: badge.urgent(),
                        })
                    }),
            };
            if is_docked {
                docked.push(button);
            } else {
                modes.push(button);
            }
            if selected {
                view.active = Some(surface_view(
                    id,
                    entry,
                    &mode_entry.title,
                    mode_entry.icon.clone().or_else(|| entry.icon.clone()),
                    None,
                    sidebar.revision,
                    sidebar.page.clone(),
                    &sidebar.document,
                    ui,
                    "sidebar",
                    width,
                ));
            }
        }
        // A mode on screen replaces the Projects list, sections and all.
        if mode.extension_id().is_some() {
            continue;
        }
        for section in &sidebar.sections {
            let Some(block) = sidebar
                .document
                .blocks
                .iter()
                .find(|block| block.id == section.block)
            else {
                continue;
            };
            let section_view = ExtensionSectionView {
                extension_id: id.clone(),
                extension_title: entry.title.clone(),
                revision: sidebar.revision,
                block: block_view(block, id, "sidebar", ui, width),
                granted_permissions: entry.granted_permissions.clone(),
            };
            match section.place {
                SidebarSectionPlace::ProjectsTop => view.sections_top.push(section_view),
                SidebarSectionPlace::ProjectsBottom => view.sections_bottom.push(section_view),
            }
        }
    }
    modes.sort_by(|left, right| left.title.cmp(&right.title));
    view.modes = modes;
    view.dock = dock_view(panels, dock, docked, ui, width);
    view
}

/// The panel below the Projects list, from the docked extensions that still offer a mode, in the
/// order the user moved them down.
fn dock_view(
    panels: &ExtensionPanels,
    dock: &ExtensionDock,
    mut buttons: Vec<ExtensionModeButton>,
    ui: &ExtensionPanelUiState,
    width: f32,
) -> Option<ExtensionDockView> {
    buttons.sort_by_key(|button| dock.docked.iter().position(|id| *id == button.extension_id));
    let active_index = dock
        .active
        .as_deref()
        .and_then(|active| {
            buttons
                .iter()
                .position(|button| button.extension_id == active)
        })
        .unwrap_or(0);
    let shown = buttons.get_mut(active_index)?;
    shown.selected = true;
    // The open panel on screen is its own badge; a folded one keeps it, on its switch button or,
    // with no switcher, on its title.
    if !dock.folded {
        shown.badge = None;
    }
    let entry = panels.0.get(&shown.extension_id)?;
    let sidebar = entry.sidebar.as_ref()?;
    let active = surface_view(
        &shown.extension_id,
        entry,
        &shown.title,
        shown.icon.clone(),
        None,
        sidebar.revision,
        sidebar.page.clone(),
        &sidebar.document,
        ui,
        "sidebar",
        width,
    );
    Some(ExtensionDockView {
        buttons,
        active,
        height: dock
            .height
            .map(|height| height as f32)
            .unwrap_or(EXTENSION_DOCK_DEFAULT_HEIGHT),
        folded: dock.folded,
    })
}

/// Whether the extension sits below the Projects list. A page that fills the sidebar never does,
/// even when the extension was moved there before it became one.
pub fn extension_is_docked(
    panels: Option<&ExtensionPanels>,
    dock: &ExtensionDock,
    extension_id: &str,
) -> bool {
    let page = panels
        .and_then(|panels| panels.0.get(extension_id))
        .and_then(|entry| entry.sidebar.as_ref())
        .and_then(|sidebar| sidebar.page.as_ref());
    page.is_none() && dock.contains(extension_id)
}

/// Whether the saved mode is an extension's that no longer offers one (turned off, uninstalled,
/// or its mode switched off in Settings): the sidebar then goes back to the projects.
pub fn extension_mode_is_gone(panels: Option<&ExtensionPanels>, mode: &SidebarMode) -> bool {
    let Some(id) = mode.extension_id() else {
        return false;
    };
    !panels
        .and_then(|panels| panels.0.get(id))
        .and_then(|entry| entry.sidebar.as_ref())
        .is_some_and(|sidebar| sidebar.mode.is_some())
}

/// The side panel views the extensions offer: `(extension id, title, icon)`, by title.
pub fn extension_side_panels(
    panels: Option<&ExtensionPanels>,
) -> Vec<(String, String, Option<String>)> {
    let mut side_panels = panels
        .map(|panels| {
            panels
                .0
                .iter()
                .filter_map(|(id, entry)| {
                    let side_panel = entry.side_panel.as_ref()?;
                    Some((
                        id.clone(),
                        side_panel.title.clone(),
                        side_panel.icon.clone().or_else(|| entry.icon.clone()),
                    ))
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    side_panels.sort_by(|left, right| left.1.cmp(&right.1));
    side_panels
}

/// An extension's side panel view: its computer-wide document, or (`scope: session`) the one
/// written for `session`, else the template every session starts from.
pub fn extension_side_panel_view(
    panels: Option<&ExtensionPanels>,
    extension_id: &str,
    session: Option<&str>,
    ui: &ExtensionPanelUiState,
    width: f32,
) -> Option<ExtensionSurfaceView> {
    let entry = panels?.0.get(extension_id)?;
    let side_panel = entry.side_panel.as_ref()?;
    let icon = side_panel.icon.clone().or_else(|| entry.icon.clone());
    let (session, revision, document) = match side_panel.scope {
        SidePanelScope::Global => (None, side_panel.revision, &side_panel.document),
        SidePanelScope::Session => {
            let session = session?;
            match side_panel.sessions.get(session) {
                Some(written) => (
                    Some(session.to_string()),
                    written.revision,
                    &written.document,
                ),
                None => (Some(session.to_string()), 0, &side_panel.document),
            }
        }
    };
    Some(surface_view(
        extension_id,
        entry,
        &side_panel.title,
        icon,
        session,
        revision,
        None,
        document,
        ui,
        "sidePanel",
        width,
    ))
}

#[allow(clippy::too_many_arguments)]
fn surface_view(
    extension_id: &str,
    entry: &ExtensionPanelEntry,
    title: &str,
    icon: Option<String>,
    session: Option<String>,
    revision: u64,
    page: Option<String>,
    document: &PanelDocument,
    ui: &ExtensionPanelUiState,
    surface: &str,
    width: f32,
) -> ExtensionSurfaceView {
    let key = ExtensionPanelUiState::surface_key(extension_id, surface);
    let tabs = document.tabs.clone().unwrap_or_default();
    // The remembered tab while the panel still has it, else the first.
    let selected = ui
        .selected_tabs
        .get(&key)
        .filter(|tab| tabs.iter().any(|known| &&known.id == tab))
        .cloned()
        .or_else(|| tabs.first().map(|tab| tab.id.clone()));
    let blocks = document
        .blocks
        .iter()
        // A block without a tab shows under every tab.
        .filter(|block| match (&block.tab, &selected) {
            (Some(tab), Some(selected)) => tab == selected,
            _ => true,
        })
        .filter(|block| !matches!(block.body, PanelBlockBody::Unknown))
        .map(|block| block_view(block, extension_id, surface, ui, width))
        .collect();
    ExtensionSurfaceView {
        extension_id: extension_id.to_string(),
        title: document.title.clone().unwrap_or_else(|| title.to_string()),
        icon,
        session,
        revision,
        page,
        tabs: tabs
            .into_iter()
            .map(|tab| ExtensionTabView {
                selected: selected.as_deref() == Some(tab.id.as_str()),
                id: tab.id,
                title: tab.title,
                icon: tab.icon,
            })
            .collect(),
        blocks,
        granted_permissions: entry.granted_permissions.clone(),
    }
}

fn block_view(
    block: &PanelBlock,
    extension_id: &str,
    surface: &str,
    ui: &ExtensionPanelUiState,
    width: f32,
) -> ExtensionBlockView {
    let (text_lines, text_truncated) = match &block.body {
        PanelBlockBody::Text { text, .. } => {
            let lines = parse_text(text);
            let expanded = ui.expanded_texts.contains(&format!(
                "{}|{}",
                ExtensionPanelUiState::surface_key(extension_id, surface),
                block.id
            ));
            if !expanded && lines.len() > TEXT_PREVIEW_LINES {
                (lines[..TEXT_PREVIEW_LINES].to_vec(), true)
            } else {
                (lines, false)
            }
        }
        _ => (Vec::new(), false),
    };
    ExtensionBlockView {
        block: block.clone(),
        map_as_tree: width < MAP_TREE_BELOW_WIDTH,
        text_lines,
        text_truncated,
    }
}

/// This computer's whole Projects list, whatever the sidebar shows right now: the Space, the tag
/// filters, hidden items and projects without sessions lifted. A panel's `project` and `session`
/// items read their hover text and right-click menu from it, so they don't depend on the Space on
/// screen (or on the extension mode, which draws no list at all).
pub fn unfiltered_local_view(
    core: &crate::Core,
    inputs: &super::inputs::SidebarInputs,
    now_ms: u64,
) -> super::view::SidebarView {
    let mut probe = super::reveal::unfiltered(inputs, SidebarMode::Projects);
    probe.ui.selected_machine_id = crate::LOCAL_MACHINE_ID.to_string();
    probe.ui.show_all_projects = true;
    super::model::SidebarViewModel::build_from_scratch(core, &probe, now_ms)
}

/// The hover text of every project and session row of `view`: by sidebar group id, and by
/// sidebar session id.
pub fn panel_ref_hover_texts(
    view: &super::view::SidebarView,
) -> (BTreeMap<String, String>, BTreeMap<String, String>) {
    let mut projects = BTreeMap::new();
    let mut sessions = BTreeMap::new();
    for group in &view.groups {
        if let Some(tooltip) = &group.core.title_tooltip {
            projects.insert(group.core.group_id.clone(), tooltip.text());
        }
        for session in &group.core.sessions {
            sessions.insert(
                session.row.sidebar_session_id.clone(),
                session.row.title_tooltip.clone(),
            );
        }
    }
    (projects, sessions)
}

/// Whether the user granted what `action` needs.
pub fn panel_action_allowed(action: &PanelAction, granted_permissions: &[String]) -> bool {
    // Without send permission a click may still open a draft.
    (action.coordinator_submit().is_some()
        && granted_permissions.iter().any(|p| p == "sessions.open"))
        || action
            .required_permission()
            .is_none_or(|needed| granted_permissions.iter().any(|granted| granted == needed))
}

/// The project a `project` item or `openProject` action names: a project id, or a path
/// (`~/dev/app`, `/home/me/dev/app`), matched against `projects` (`(project id, path)`).
pub fn resolve_panel_project<'a>(
    reference: &str,
    projects: impl IntoIterator<Item = (&'a str, Option<&'a str>)>,
    home: Option<&str>,
) -> Option<String> {
    let reference = reference.trim();
    let wanted = normalize_path(reference, home);
    let mut by_path = None;
    for (project_id, path) in projects {
        if project_id == reference {
            return Some(project_id.to_string());
        }
        if by_path.is_none() && path.is_some_and(|path| normalize_path(path, home) == wanted) {
            by_path = Some(project_id.to_string());
        }
    }
    by_path
}

/// The session a `messageCoordinator` action opens: `project_id`'s main coordinator on that
/// computer (`isMainCoordinator`, server/src/coordinators/main_coordinator.rs). A gxserver older
/// than that flag marks none, so its project's most recently active coordinator stands in.
pub fn panel_project_coordinator<'a>(
    project_id: &str,
    sessions: impl IntoIterator<Item = &'a ghostex_gx_protocol::presentation::PresentationSession>,
) -> Option<String> {
    let coordinators: Vec<_> = sessions
        .into_iter()
        .filter(|session| {
            session.project_id == project_id
                && session.coordinator_role.as_deref() == Some("coordinator")
        })
        .collect();
    coordinators
        .iter()
        .find(|session| session.is_main_coordinator)
        .or_else(|| {
            coordinators
                .iter()
                .max_by(|left, right| left.last_active_at.cmp(&right.last_active_at))
        })
        .map(|session| session.session_id.clone())
}

fn normalize_path(path: &str, home: Option<&str>) -> String {
    let expanded = match (path.strip_prefix('~'), home) {
        (Some(rest), Some(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{}{rest}", home.trim_end_matches('/'))
        }
        _ => path.to_string(),
    };
    let trimmed = expanded.trim_end_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        trimmed.to_string()
    }
}

/// A text block's Markdown subset: paragraphs, `-`/`*` bullets, `1.` numbered items, and
/// `**bold**`, `*italic*`/`_italic_`, `` `code` `` and `[label](url)` inside a line.
pub fn parse_text(text: &str) -> Vec<TextLine> {
    let mut lines: Vec<TextLine> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() {
            if lines
                .last()
                .is_some_and(|last| last.kind != TextLineKind::Gap)
            {
                lines.push(TextLine {
                    kind: TextLineKind::Gap,
                    spans: Vec::new(),
                });
            }
            continue;
        }
        let (kind, body) =
            if let Some(rest) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
                (TextLineKind::Bullet, rest)
            } else if let Some((number, rest)) = line.split_once(". ").filter(|(number, _)| {
                !number.is_empty()
                    && number.len() <= 3
                    && number.bytes().all(|byte| byte.is_ascii_digit())
            }) {
                (TextLineKind::Numbered(number.parse().unwrap_or(1)), rest)
            } else {
                (TextLineKind::Paragraph, line)
            };
        lines.push(TextLine {
            kind,
            spans: parse_spans(body),
        });
    }
    while lines
        .last()
        .is_some_and(|last| last.kind == TextLineKind::Gap)
    {
        lines.pop();
    }
    lines
}

fn parse_spans(text: &str) -> Vec<TextSpan> {
    let mut spans: Vec<TextSpan> = Vec::new();
    let mut current = TextSpan::default();
    let (mut bold, mut italic) = (false, false);
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    let flush = |current: &mut TextSpan, spans: &mut Vec<TextSpan>, bold: bool, italic: bool| {
        if !current.text.is_empty() {
            spans.push(std::mem::take(current));
        }
        current.bold = bold;
        current.italic = italic;
    };
    while index < chars.len() {
        let rest: String = chars[index..].iter().collect();
        if rest.starts_with("**") {
            flush(&mut current, &mut spans, !bold, italic);
            bold = !bold;
            index += 2;
            continue;
        }
        // `snake_case` stays literal: `_` opens italics only at a word's start.
        let word_inside = index > 0 && chars[index - 1].is_alphanumeric();
        if (chars[index] == '*' || (chars[index] == '_' && (italic || !word_inside)))
            && (italic || rest[1..].contains(chars[index]))
        {
            flush(&mut current, &mut spans, bold, !italic);
            italic = !italic;
            index += 1;
            continue;
        }
        if chars[index] == '`' {
            if let Some(end) = rest[1..].find('`') {
                flush(&mut current, &mut spans, bold, italic);
                spans.push(TextSpan {
                    text: rest[1..1 + end].to_string(),
                    code: true,
                    ..TextSpan::default()
                });
                index += rest[..end + 2].chars().count();
                continue;
            }
        }
        if chars[index] == '[' {
            if let Some((label, url, used)) = parse_link(&rest) {
                flush(&mut current, &mut spans, bold, italic);
                spans.push(TextSpan {
                    text: label,
                    bold,
                    italic,
                    link: Some(url),
                    ..TextSpan::default()
                });
                index += used;
                continue;
            }
        }
        current.text.push(chars[index]);
        index += 1;
    }
    flush(&mut current, &mut spans, bold, italic);
    spans
}

/// `[label](url)` at the start of `rest`: the label, the url, and how many characters it used.
fn parse_link(rest: &str) -> Option<(String, String, usize)> {
    let close = rest.find("](")?;
    let end = rest[close + 2..].find(')')? + close + 2;
    let label = rest[1..close].to_string();
    let url = rest[close + 2..end].trim().to_string();
    let safe = url.starts_with("https://") || url.starts_with("http://");
    (!label.is_empty() && safe).then(|| (label, url, rest[..=end].chars().count()))
}

#[cfg(test)]
mod mode_row_tests {
    use super::*;

    fn modes(count: usize, on: Option<usize>) -> Vec<ExtensionModeButton> {
        (0..count)
            .map(|index| ExtensionModeButton {
                extension_id: format!("sidebar-{index}"),
                title: format!("Sidebar {index}"),
                icon: None,
                selected: on == Some(index),
                fills_sidebar: false,
                badge: None,
            })
            .collect()
    }

    fn shape(count: usize, room: usize) -> (usize, usize) {
        let row = ExtensionModeRow::new(modes(count, None), room);
        (row.own.len(), row.behind_dots.len())
    }

    #[test]
    fn the_third_sidebar_goes_behind_the_dots() {
        assert_eq!(shape(0, 9), (0, 0));
        assert_eq!(shape(1, 9), (1, 0));
        assert_eq!(shape(2, 9), (2, 0));
        assert_eq!(shape(3, 9), (2, 1));
        assert_eq!(shape(6, 9), (2, 4));
    }

    #[test]
    fn a_narrow_row_keeps_every_sidebar_within_reach() {
        for count in 1..6 {
            for room in 0..6 {
                let row = ExtensionModeRow::new(modes(count, None), room);
                assert_eq!(row.own.len() + row.behind_dots.len(), count);
                assert!(row.buttons() <= room.max(1), "{count} in {room}");
                assert!(row.buttons() <= extension_mode_buttons_at_most(count));
            }
        }
    }

    #[test]
    fn switching_a_sidebar_on_moves_no_button() {
        let ids = |row: &ExtensionModeRow| -> Vec<String> {
            (row.own.iter().map(|mode| mode.extension_id.clone())).collect()
        };
        let off = ExtensionModeRow::new(modes(4, None), 3);
        for on in 0..4 {
            let row = ExtensionModeRow::new(modes(4, Some(on)), 3);
            assert_eq!(ids(&row), ids(&off));
            assert_eq!(row.on_behind_dots().is_some(), on >= 2);
        }
    }
}
