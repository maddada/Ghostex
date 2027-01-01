//! The menus of the search line's filters and of the prompt editor: which select each one shows, and
//! the frosted host window it draws in under window glass.
use super::chrome::{
    QuickAccessMenuPaint, QuickAccessMenuState, quick_access_select_menu, segments_as_select,
};
use super::model::{QuickAccessSelect, QuickAccessSnapshot, QuickAccessToolbar};
use super::palette::QuickAccessPalette;
use super::window::GpuiQuickAccessWindow;
use gpui::{AnyElement, Context, IntoElement as _, Window, div};
use std::rc::Rc;

pub(super) fn view_select(snapshot: &QuickAccessSnapshot) -> Option<QuickAccessSelect> {
    match &snapshot.toolbar {
        QuickAccessToolbar::Sessions { scope, scopes, .. } => {
            Some(segments_as_select(scopes, scope))
        }
        QuickAccessToolbar::Prompts { view, views, .. } => Some(segments_as_select(views, view)),
        QuickAccessToolbar::None => None,
    }
}

pub(super) fn project_select(snapshot: &QuickAccessSnapshot) -> Option<QuickAccessSelect> {
    match &snapshot.toolbar {
        QuickAccessToolbar::Sessions { projects, .. }
        | QuickAccessToolbar::Prompts { projects, .. } => Some(projects.clone()),
        QuickAccessToolbar::None => None,
    }
}

pub(super) fn tag_select(snapshot: &QuickAccessSnapshot) -> Option<QuickAccessSelect> {
    match &snapshot.toolbar {
        QuickAccessToolbar::Sessions { tags, .. } | QuickAccessToolbar::Prompts { tags, .. } => {
            Some(tags.clone())
        }
        QuickAccessToolbar::None => None,
    }
}

/// The search line's pickers and the editor's, in the order their menus stack.
pub(super) const QUICK_ACCESS_PICKERS: [&str; 5] =
    ["view", "project", "tag", "editorProject", "editorTag"];

/// Menus under window glass: each draws in a frosted host window over this one
/// (`QuickAccessMenuPaint`).
impl GpuiQuickAccessWindow {
    /// Whether the menus draw in frosted host windows (macOS and Windows, window glass on when this opened).
    pub(super) fn hosts_menus(&self) -> bool {
        self.glass && crate::app::window::frosted_host::frosted_hosting_active()
    }

    fn picker_state(&self, which: &str) -> &QuickAccessMenuState {
        match which {
            "view" => &self.view_menu,
            "project" => &self.project_menu,
            "tag" => &self.tag_menu,
            "editorProject" => &self.editor_project_menu,
            _ => &self.editor_tag_menu,
        }
    }

    fn picker_state_mut(&mut self, which: &str) -> &mut QuickAccessMenuState {
        match which {
            "view" => &mut self.view_menu,
            "project" => &mut self.project_menu,
            "tag" => &mut self.tag_menu,
            "editorProject" => &mut self.editor_project_menu,
            _ => &mut self.editor_tag_menu,
        }
    }

    fn picker_id(which: &str) -> &'static str {
        match which {
            "view" => "quick-access-view-menu",
            "project" => "quick-access-project-menu",
            "tag" => "quick-access-tag-menu",
            "editorProject" => "quick-access-editor-project-menu",
            _ => "quick-access-editor-tag-menu",
        }
    }

    /// One picker's menu, drawn as `paint` asks, while it is open.
    pub(super) fn picker_menu(
        &self,
        which: &'static str,
        p: &QuickAccessPalette,
        paint: &QuickAccessMenuPaint,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let snapshot = self.snapshot.as_ref()?;
        let (select, min_width) = match which {
            "view" => (view_select(snapshot).unwrap_or_default(), 160.0),
            "project" => (project_select(snapshot).unwrap_or_default(), 240.0),
            "tag" => (tag_select(snapshot).unwrap_or_default(), 224.0),
            "editorProject" => (snapshot.editor.as_ref()?.projects.clone(), 240.0),
            _ => (snapshot.editor.as_ref()?.tags.clone(), 224.0),
        };
        quick_access_select_menu(
            p,
            &select,
            self.picker_state(which),
            Self::picker_id(which),
            min_width,
            paint,
            move |this: &mut Self, value, _window, cx| {
                this.choose_menu_value(which, value, cx);
                cx.notify();
            },
            move |this: &mut Self, _window, cx| {
                this.picker_state_mut(which).close();
                cx.notify();
            },
            window,
            cx,
        )
    }

    /// Shows the open menu in its frosted host window at the frame its stand-in laid out, and
    /// hides the host windows no menu needs.
    pub(super) fn sync_menu_hosts(&self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::app::window::frosted_host::{
            FrostedHostKind, hide_frosted_host, show_frosted_host,
        };
        let open_pickers = QUICK_ACCESS_PICKERS
            .into_iter()
            .filter(|which| self.hosts_menus() && self.picker_state(which).open)
            .collect::<Vec<_>>();
        let actions_open = self.hosts_menus() && self.context_menu.is_some();
        // The actions menu stacks above the pickers, so it takes the host when both are open.
        let open = if actions_open {
            Some((
                FrostedHostKind::QuickAccessActions,
                None,
                "quick-access-context-menu",
            ))
        } else {
            open_pickers.first().map(|which| {
                (
                    FrostedHostKind::QuickAccessPicker,
                    Some(*which),
                    Self::picker_id(which),
                )
            })
        };
        // Until the stand-in has laid the menu out there is no frame to show it at.
        let shown = {
            let mut frames = self.menu_frames.borrow_mut();
            frames.retain(|(id, _)| {
                (actions_open && *id == "quick-access-context-menu")
                    || open_pickers
                        .iter()
                        .any(|which| Self::picker_id(which) == *id)
            });
            open.and_then(|(kind, which, id)| {
                let (_, frame) = frames.iter().find(|(laid_out, _)| *laid_out == id)?;
                Some((kind, which, *frame))
            })
        };
        for kind in [
            FrostedHostKind::QuickAccessPicker,
            FrostedHostKind::QuickAccessActions,
        ] {
            if shown.is_none_or(|(shown, _, _)| shown != kind) {
                hide_frosted_host(kind, cx);
            }
        }
        let Some((kind, which, frame)) = shown else {
            return;
        };
        let view = cx.weak_entity();
        show_frosted_host(
            kind,
            window.window_handle(),
            frame,
            None,
            Rc::new(move |window, cx| {
                view.update(cx, |this, cx| {
                    let p = this.palette();
                    match which {
                        Some(which) => {
                            this.picker_menu(which, &p, &QuickAccessMenuPaint::Hosted, window, cx)
                        }
                        None => this.context_menu.as_ref().map(|menu| {
                            this.render_context_menu(&p, menu, &QuickAccessMenuPaint::Hosted, cx)
                        }),
                    }
                })
                .ok()
                .flatten()
                .unwrap_or_else(|| div().into_any_element())
            }),
            None,
            cx,
        );
    }
}
