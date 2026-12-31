//! The dialogs' field to pick a project: a select whose list has a filter field and a limited height.
//!
//! CDXC:Projects 2027-01-01 SEE-ALSO: the user's decision and the menus' project list in
//! packages/gx-core/src/sidebar_menu/project_picker.rs.

use super::*;
use gpui::{AnyElement, App, AppContext as _, Context, Entity, Subscription, Window};
use gpui_component::input::{InputEvent, InputState};

/// A project to pick.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ModalProjectChoice {
    pub(crate) name: String,
    /// What tells it from another one with its name (gx-core `same_name_notes`).
    pub(crate) note: Option<String>,
}

pub(crate) struct ModalProjectPicker {
    pub(crate) select: ModalSelect,
    filter: Entity<InputState>,
    _typed: Subscription,
}

impl ModalProjectPicker {
    /// `of` finds the picker in its dialog.
    pub(crate) fn new<V: 'static>(
        of: fn(&mut V) -> &mut Self,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Self {
        let filter =
            cx.new(|cx| InputState::new(window, cx).placeholder(tr_text("Search projects")));
        let typed = cx.subscribe(&filter, move |dialog: &mut V, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                of(dialog).select.highlight = Some(0);
                cx.notify();
            }
        });
        Self {
            select: ModalSelect::new(),
            filter,
            _typed: typed,
        }
    }

    /// Opens it with an empty filter that takes the keyboard, on the project picked now; or closes
    /// it. The dialog takes the keyboard back when it closes.
    pub(crate) fn toggle(&mut self, picked: Option<usize>, window: &mut Window, cx: &mut App) {
        self.select.toggle(picked);
        if self.select.open {
            self.filter.update(cx, |filter, cx| {
                filter.set_value("", window, cx);
                filter.focus(window, cx);
            });
        }
    }

    /// The projects the filter leaves, by their place in `projects`.
    fn left(&self, projects: &[ModalProjectChoice], cx: &App) -> Vec<usize> {
        let typed = self.filter.read(cx).value();
        (projects.iter().enumerate())
            .filter(|(_, project)| {
                let note = project.note.as_deref().unwrap_or_default();
                modal_select_filter_matches(&typed, &format!("{} {note}", project.name))
            })
            .map(|(at, _)| at)
            .collect()
    }

    /// A key while it is open; a pick names the project's place in `projects`. What is typed is
    /// `Ignored`: it goes to the filter.
    pub(crate) fn handle_key(
        &mut self,
        key: &str,
        projects: &[ModalProjectChoice],
        cx: &App,
    ) -> ModalSelectKey {
        if !matches!(key, "up" | "down" | "enter" | "escape") {
            return ModalSelectKey::Ignored;
        }
        let left = self.left(projects, cx);
        if key == "enter" && left.is_empty() {
            return ModalSelectKey::Consumed;
        }
        match self.select.handle_key(key, left.len()) {
            ModalSelectKey::Choose(row) => {
                (left.get(row)).map_or(ModalSelectKey::Consumed, |at| ModalSelectKey::Choose(*at))
            }
            other => other,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn menu<V: 'static>(
        &self,
        p: &ModalPalette,
        id: &'static str,
        projects: &[ModalProjectChoice],
        on_choose: impl Fn(&mut V, usize, &mut Window, &mut Context<V>) + Clone + 'static,
        on_dismiss: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
        window: &Window,
        cx: &mut Context<V>,
    ) -> Option<AnyElement> {
        let left = self.left(projects, cx);
        let rows: Vec<ModalSearchableSelectRow> = (left.iter())
            .map(|at| ModalSearchableSelectRow {
                label: projects[*at].name.clone(),
                note: projects[*at].note.clone(),
                disabled: false,
            })
            .collect();
        let filter = self.filter.clone();
        modal_searchable_select_menu(
            p,
            &self.select,
            id,
            &self.filter,
            &rows,
            ghostex_i18n::tr("No project matches"),
            move |dialog: &mut V, row, window, cx| {
                if let Some(at) = left.get(row) {
                    on_choose(dialog, *at, window, cx);
                }
            },
            move |_, window, cx| {
                filter.update(cx, |filter, cx| filter.set_value("", window, cx));
            },
            on_dismiss,
            window,
            cx,
        )
    }
}
