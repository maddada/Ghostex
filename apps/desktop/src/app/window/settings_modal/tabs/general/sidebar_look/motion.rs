//! What the Sidebar page's preview shows for the saved settings, and how each part a change shows
//! or hides is moving. The page saves at once like every other Settings row, so the motion
//! compares each frame's settings with the last ones it drew: a change made on this page, by the
//! Preset, from the sidebar's own menus or with `ghostex settings set` moves the preview alike.
use super::super::super::super::store::SettingsValues;
use crate::fold_motion::bezier;
use std::collections::HashMap;
use std::time::Duration;
use web_time::Instant;

/// How long a part that appears takes to grow in.
const GROW: Duration = Duration::from_millis(450);
/// How long the highlight around a part that just appeared lasts.
const GLOW: Duration = Duration::from_millis(1600);
/// How long a part that goes away stays outlined before it folds out.
const HOLD: Duration = Duration::from_millis(550);
/// How long it then takes to fold out.
const SHRINK: Duration = Duration::from_millis(400);
/// How long the line under the preview names a change.
const NAMED: Duration = Duration::from_millis(4000);

/// A part of the preview one of the page's settings shows or hides.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Part {
    /// The project and session group headers: the Project sidebar's, or the Unified sidebar's
    /// while it is grouped by project.
    ProjectHeaders,
    /// The Unified sidebar's tag groups (`groupSessionsByTags`).
    TagGroups,
    /// The Unified sidebar's Moving section for working sessions (`unifiedWorkingSection`).
    MovingSection,
    /// The Project sidebar's collapsed Working section (`groupWorkingSessions`).
    WorkingSection,
    /// A project with no sessions, hidden by `sidebarHideProjectsWithoutSessions`.
    EmptyProject,
    /// The faded sessions of a computer that isn't connected (`sidebarHideDisconnectedMachines`).
    OfflineRow,
    /// A tab for each computer (`sidebarSeparateByMachine`).
    ComputerTabs,
    /// A group of sessions inside a project (`allowSubprojectSessionGroups`).
    SessionGroup,
    /// A second copy of a repository as its own project: while `sidebarMergeRepositoryCopies` is
    /// off, and always with a tab per computer.
    RepoCopy,
    /// The row of Space icons at the top (`sidebarSpacesEnabled`).
    SpacesBar,
    /// The Active projects star at the start of the Spaces bar.
    ActiveStar,
    /// The wash of the selected Space's colour (`sidebarSpaceTint`).
    SpaceTint,
    /// The session list as a whole; it always shows, and is outlined while an order row is
    /// pointed at.
    SessionList,
    /// The wide New session button (`sidebarShowNewSessionButton`).
    NewSessionButton,
    /// The headers' new-session buttons at rest (`sidebarHeaderNewSessionAlwaysShown`).
    HeaderNewSession,
    ProjectIcons,
    DiffStats,
    FileCount,
    LastActive,
    ShortSessionIds,
    /// Agent icons only while a row is pointed at.
    AgentIconsOnHover,
    QuestionHighlight,
    BoldCoordinator,
    CoordinatorLinks,
    CoordinatorLinksLine,
    /// Computer icons only while a row is pointed at.
    ComputerIconsOnHover,
    ComputerMark,
    /// The line of links under the open session.
    LinksSelected,
    /// The line of links under the other session with links.
    LinksOther,
    /// The link count on the cards (`sidebarSessionLinks` Badge).
    LinkBadges,
}

impl Part {
    /// What the line under the preview calls the part.
    pub(super) fn label(self) -> &'static str {
        match self {
            Part::ProjectHeaders => "Project headers",
            Part::TagGroups => "Tag groups",
            Part::MovingSection => "Moving section",
            Part::WorkingSection => "Working section",
            Part::EmptyProject => "Projects without sessions",
            Part::OfflineRow => "Offline computer's sessions",
            Part::ComputerTabs => "A tab per computer",
            Part::SessionGroup => "Session group in a project",
            Part::RepoCopy => "Repository copy as its own project",
            Part::SpacesBar => "Spaces bar",
            Part::ActiveStar => "Active projects star",
            Part::SpaceTint => "Space colour",
            Part::SessionList => "Session list",
            Part::NewSessionButton => "New session button",
            Part::HeaderNewSession => "New session on headers",
            Part::ProjectIcons => "Project icons",
            Part::DiffStats => "Project git stats",
            Part::FileCount => "Changed-file count",
            Part::LastActive => "Last active time",
            Part::ShortSessionIds => "Short session IDs",
            Part::AgentIconsOnHover => "Agent icons only on hover",
            Part::QuestionHighlight => "Unanswered question highlight",
            Part::BoldCoordinator => "Bold coordinator title",
            Part::ComputerIconsOnHover => "Computer icons only on hover",
            Part::ComputerMark => "Mark on this computer",
            Part::LinksSelected => "Links under the open session",
            Part::LinksOther => "Links under every session",
            Part::CoordinatorLinks | Part::CoordinatorLinksLine => "Coordinator links",
            Part::LinkBadges => "Link badges",
        }
    }
}

/// The parts a setting changes, lit in the preview while its row is pointed at.
pub(super) fn parts_of(key: &str) -> &'static [Part] {
    match key {
        "sidebarSettingsPreset" => &[
            Part::ProjectIcons,
            Part::AgentIconsOnHover,
            Part::LastActive,
            Part::DiffStats,
            Part::FileCount,
        ],
        "sidebarView" | "unifiedSessionOrder" | "unifiedOneLineCards" | "projectSessionOrder" => {
            &[Part::SessionList]
        }
        "sidebarSeparateByMachine" => &[Part::ComputerTabs],
        "sidebarMergeRepositoryCopies" => &[Part::RepoCopy],
        "allowSubprojectSessionGroups" => &[Part::SessionGroup],
        "sidebarSpacesEnabled" => &[Part::SpacesBar],
        "sidebarActiveProjects" => &[Part::ActiveStar],
        "sidebarSpaceTint" => &[Part::SpaceTint],
        "groupSessionsByTags" => &[Part::TagGroups],
        "unifiedGroupByProject" => &[Part::ProjectHeaders],
        "unifiedWorkingSection" => &[Part::MovingSection],
        "groupWorkingSessions" => &[Part::WorkingSection],
        "sidebarHideProjectsWithoutSessions" => &[Part::EmptyProject],
        "sidebarHideDisconnectedMachines" => &[Part::OfflineRow],
        "sidebarShowNewSessionButton" => &[Part::NewSessionButton],
        "sidebarHeaderNewSessionAlwaysShown" => &[Part::HeaderNewSession],
        "sidebarCardDetails" => &[
            Part::ProjectIcons,
            Part::AgentIconsOnHover,
            Part::LastActive,
            Part::DiffStats,
            Part::FileCount,
        ],
        "highlightPendingQuestions" => &[Part::QuestionHighlight],
        "showShortSessionIds" => &[Part::ShortSessionIds],
        "sessionsBoldCoordinatorTitle" => &[Part::BoldCoordinator],
        "showCoordinatorLinks" => &[Part::CoordinatorLinks, Part::CoordinatorLinksLine],
        "sidebarSessionLinks" => &[Part::LinksSelected, Part::LinksOther, Part::LinkBadges],
        "hideComputerIconUntilHover" => &[Part::ComputerIconsOnHover],
        "markComputerYouAreOn" => &[Part::ComputerMark],
        _ => &[],
    }
}

/// Every part and whether `values` show it.
fn parts(values: &SettingsValues) -> Vec<(Part, bool)> {
    let on = |key: &str| values.bool(key);
    let links = values.string("sidebarSessionLinks");
    let layout = Layout::of(values);
    let spaces = ghostex_settings_catalog::spaces::enabled_with(|key| Some(values.bool(key)));
    vec![
        (
            Part::ProjectHeaders,
            !layout.unified || (layout.by_project && !layout.tags),
        ),
        (Part::TagGroups, layout.tags),
        (
            Part::MovingSection,
            layout.unified && !layout.tags && on("unifiedWorkingSection"),
        ),
        (
            Part::WorkingSection,
            !layout.unified && on("groupWorkingSessions"),
        ),
        (
            Part::EmptyProject,
            !layout.unified && !on("sidebarHideProjectsWithoutSessions"),
        ),
        (
            Part::OfflineRow,
            !layout.unified && !layout.separate && !on("sidebarHideDisconnectedMachines"),
        ),
        (Part::ComputerTabs, layout.separate),
        (
            Part::SessionGroup,
            !layout.unified && on("allowSubprojectSessionGroups"),
        ),
        (
            Part::RepoCopy,
            !layout.unified && (layout.separate || !on("sidebarMergeRepositoryCopies")),
        ),
        (Part::SpacesBar, spaces),
        (
            Part::ActiveStar,
            spaces && on(ghostex_settings_catalog::spaces::ACTIVE_PROJECTS_KEY),
        ),
        (
            Part::SpaceTint,
            spaces && on(ghostex_settings_catalog::spaces::TINT_KEY),
        ),
        (Part::SessionList, true),
        (Part::NewSessionButton, on("sidebarShowNewSessionButton")),
        (
            Part::HeaderNewSession,
            on("sidebarHeaderNewSessionAlwaysShown"),
        ),
        (Part::ProjectIcons, on("showProjectIcons")),
        (Part::DiffStats, !on("hideProjectHeaderDiffStats")),
        (Part::FileCount, on("showProjectEditorDiffFileCount")),
        (Part::LastActive, !on("hideLastActiveTimeOnSessionCards")),
        (Part::ShortSessionIds, on("showShortSessionIds")),
        (
            Part::AgentIconsOnHover,
            on("hideSessionAgentIconUntilHover"),
        ),
        (Part::QuestionHighlight, on("highlightPendingQuestions")),
        (Part::BoldCoordinator, on("sessionsBoldCoordinatorTitle")),
        (Part::ComputerIconsOnHover, on("hideComputerIconUntilHover")),
        (Part::ComputerMark, on("markComputerYouAreOn")),
        (
            Part::LinksSelected,
            matches!(links.as_str(), "always" | "selected" | "open"),
        ),
        (Part::LinksOther, links == "always"),
        (
            Part::CoordinatorLinks,
            on("showCoordinatorLinks")
                && (layout.unified || matches!(links.as_str(), "badge" | "openBadge")),
        ),
        (
            Part::CoordinatorLinksLine,
            on("showCoordinatorLinks")
                && !layout.unified
                && matches!(links.as_str(), "always" | "open"),
        ),
        (
            Part::LinkBadges,
            matches!(links.as_str(), "badge" | "openBadge"),
        ),
    ]
}

/// How the saved settings arrange the preview's list: which sidebar, how it groups, and the
/// order of its sessions. A change here moves rows at once; the parts it brings in or takes away
/// grow or fold as usual.
#[derive(Clone, Debug)]
pub(super) struct Layout {
    pub(super) unified: bool,
    /// The Unified sidebar grouped by Session Tags.
    pub(super) tags: bool,
    /// The Unified sidebar grouped by project.
    pub(super) by_project: bool,
    /// A tab for each computer.
    pub(super) separate: bool,
    /// `unifiedSessionOrder` or `projectSessionOrder`, for the sidebar shown.
    pub(super) order: String,
}

impl Layout {
    pub(super) fn of(values: &SettingsValues) -> Self {
        let unified = values.string("sidebarView") == "unified";
        Self {
            unified,
            tags: unified && values.bool("groupSessionsByTags"),
            by_project: unified && values.bool("unifiedGroupByProject"),
            separate: values.bool("sidebarSeparateByMachine"),
            order: values.string(if unified {
                "unifiedSessionOrder"
            } else {
                "projectSessionOrder"
            }),
        }
    }
}

/// How a part is drawn this frame.
#[derive(Clone, Copy)]
pub(super) struct Look {
    /// How much of its size it takes, 0 (gone) to 1.
    pub(super) size: f32,
    /// The strength of the highlight around a part that just appeared, 0 to 1.
    pub(super) glow: f32,
    /// Outlined as going away.
    pub(super) leaving: bool,
    /// Outlined because the row of a setting that changes it is pointed at.
    pub(super) lit: bool,
}

#[derive(Default)]
pub(crate) struct SidebarLookMotion {
    /// What the last frame showed; `None` before the first.
    last: Option<HashMap<Part, bool>>,
    /// When each part last appeared (`true`) or went away.
    changes: HashMap<Part, (bool, Instant)>,
    /// The row the pointer is on, by its key; its parts are outlined in the preview.
    pub(super) lit: Option<&'static str>,
}

impl SidebarLookMotion {
    /// Takes this frame's settings: a part that shows or hides since the last frame starts
    /// moving (`animate` false settles it at once). Returns whether a part shows.
    pub(super) fn observe(
        &mut self,
        values: &SettingsValues,
        animate: bool,
    ) -> HashMap<Part, bool> {
        let now: HashMap<Part, bool> = parts(values).into_iter().collect();
        if let Some(last) = &self.last {
            let at = Instant::now();
            for (part, shown) in &now {
                if last.get(part) != Some(shown) {
                    if animate {
                        self.changes.insert(*part, (*shown, at));
                    } else {
                        self.changes.remove(part);
                    }
                }
            }
        }
        self.last = Some(now.clone());
        now
    }

    /// How `part` is drawn now that the settings `show` it or not.
    pub(super) fn look(&self, part: Part, show: bool) -> Look {
        let lit = self.lit.is_some_and(|key| parts_of(key).contains(&part));
        let settled = Look {
            size: if show { 1.0 } else { 0.0 },
            glow: 0.0,
            leaving: false,
            lit,
        };
        let Some((appeared, at)) = self.changes.get(&part).copied() else {
            return settled;
        };
        if appeared != show {
            return settled;
        }
        let elapsed = at.elapsed();
        let fraction = |from: Duration, length: Duration| {
            (elapsed.saturating_sub(from).as_secs_f32() / length.as_secs_f32()).min(1.0)
        };
        if appeared {
            Look {
                size: bezier(fraction(Duration::ZERO, GROW), 0.22, 1.0, 0.36, 1.0),
                glow: 1.0 - fraction(Duration::ZERO, GLOW),
                leaving: false,
                lit,
            }
        } else if elapsed < HOLD + SHRINK {
            Look {
                size: 1.0 - bezier(fraction(HOLD, SHRINK), 0.22, 1.0, 0.36, 1.0),
                glow: 0.0,
                leaving: true,
                lit,
            }
        } else {
            settled
        }
    }

    /// The parts that changed in the last few seconds, newest first, and whether each now shows.
    pub(super) fn recent(&self) -> Vec<(Part, bool)> {
        let mut recent: Vec<(Part, bool, Instant)> = self
            .changes
            .iter()
            .filter(|(_, (_, at))| at.elapsed() < NAMED)
            .map(|(part, (shown, at))| (*part, *shown, *at))
            .collect();
        recent.sort_by(|a, b| b.2.cmp(&a.2));
        recent
            .into_iter()
            .map(|(part, shown, _)| (part, shown))
            .collect()
    }

    /// Whether anything still moves or a change is still named, so the page asks for a frame.
    pub(super) fn animating(&self) -> bool {
        let longest = GLOW.max(HOLD + SHRINK).max(NAMED);
        self.changes.values().any(|(_, at)| at.elapsed() < longest)
    }
}
