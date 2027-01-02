//! Making a Space where the list is, for someone who starts with them: its name and the projects
//! that go in, in one step, so the new Space is never empty and nothing opens over the app. People
//! who already use Spaces keep the New Space dialog.

use super::super::appearance::SidebarAppearance;
use super::super::focus_order::SidebarStopPlace;
use super::super::project_tile::{ProjectMark, project_icon_element};
use super::answers;
use crate::{GhostexGpuiApp, app::helpers::*};
use ghostex_gx_core::{
    MachineId, SidebarMode, SpaceMemberKind, SpaceStartRow, project_sidebar_icon_data_url,
    project_sidebar_icon_tile, space_start_rows,
};
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Entity, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, ScrollHandle, StatefulInteractiveElement as _, Styled as _, Subscription,
    Window, div, px,
};
use gpui_component::input::{Escape, Input, InputEvent, InputState};
use gpui_component::{h_flex, v_flex};

pub(crate) struct SpaceMaker {
    pub(crate) input: Entity<InputState>,
    rows: Vec<MakerRow>,
    /// Where the sidebar stood when it opened: going to another place closes it.
    place: MakerPlace,
    /// The icon and colour the Space gets.
    look: (&'static str, &'static str),
    scroll: ScrollHandle,
    _subscription: Subscription,
}

/// The computer, the Space and the mode the sidebar shows.
#[derive(PartialEq)]
struct MakerPlace {
    machine: String,
    space: Option<String>,
    mode: SidebarMode,
}

struct MakerRow {
    row: SpaceStartRow,
    mark: Option<ProjectMark>,
    ticked: bool,
}

impl SpaceMaker {
    /// A Space needs a name and something in it; without a project to tick the name is enough.
    fn ready(&self, cx: &gpui::App) -> bool {
        !self.input.read(cx).value().trim().is_empty()
            && (self.rows.is_empty() || self.rows.iter().any(|row| row.ticked))
    }
}

impl GhostexGpuiApp {
    /// New Space opens in the list's place: nobody has a Space yet, or this person's first one was
    /// made there.
    pub(crate) fn makes_spaces_in_place(&self) -> bool {
        (self.native_sidebar.space_start.no_space || answers::started_here())
            && self
                .native_sidebar
                .snapshot
                .as_ref()
                .is_some_and(|snapshot| {
                    snapshot.selected_machine_id == ghostex_gx_core::LOCAL_MACHINE_ID
                })
    }

    pub(crate) fn open_space_maker(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        // New Space again, while one is being made: what is typed and ticked stays.
        if let Some(maker) = &self.native_sidebar.space_start.maker {
            let input = maker.input.clone();
            self.reclaim_gpui_root_for_native_chat_composer(window);
            input.update(cx, |input, cx| input.focus(window, cx));
            return;
        }
        let store = self.gx_store.core.presentation();
        let machine = store.machine(&MachineId::Local);
        let rows: Vec<MakerRow> = space_start_rows(store, &self.gx_store.sidebar_list.last_inputs)
            .into_iter()
            .map(|row| {
                let mark = machine
                    .filter(|_| row.kind == SpaceMemberKind::Project)
                    .and_then(|machine| {
                        project_sidebar_icon_tile(machine, &row.id)
                            .map(ProjectMark::Tile)
                            .or_else(|| {
                                let picture = project_sidebar_icon_data_url(machine, &row.id)?;
                                super::super::images::sidebar_image(&picture)
                                    .map(ProjectMark::Picture)
                            })
                    });
                MakerRow {
                    row,
                    mark,
                    ticked: false,
                }
            })
            .collect();
        let (another, look) = self.gx_store_next_space();
        let hint = if another {
            tr("Name, such as Private")
        } else {
            tr("Name, such as Work")
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(hint));
        let subscription = cx.subscribe_in(&input, window, |app, _, event, _, cx| match event {
            InputEvent::Focus => {
                // As for a Project Group's name (CDXC:FocusRouting 2026-09-19 in rename.rs).
                app.drop_pending_browser_keyboard_handoff();
                app.reclaim_gpui_root_for_chrome_input_focus();
            }
            InputEvent::PressEnter { .. } => app.make_space_in_place(cx),
            InputEvent::Change => cx.notify(),
            _ => {}
        });
        // The list moves a Space switch on as it is drawn, and the maker stands in its place.
        self.native_sidebar.space_gesture.end_transition();
        self.native_sidebar.space_start.maker = Some(SpaceMaker {
            input: input.clone(),
            place: self.space_maker_place(),
            rows,
            look,
            scroll: ScrollHandle::new(),
            _subscription: subscription,
        });
        // The field takes the window's keyboard (CDXC:FocusRouting 2026-12-17 in rename.rs).
        self.reclaim_gpui_root_for_native_chat_composer(window);
        input.update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    fn space_maker_place(&self) -> MakerPlace {
        let ui = &self.gx_store.sidebar_list.last_inputs.ui;
        let machine = ui.section_key();
        MakerPlace {
            space: ui.collapse.selected_space_by_section.get(&machine).cloned(),
            mode: self.gx_store_sidebar_mode(),
            machine,
        }
    }

    /// Closes the maker once the sidebar shows another Space, computer or mode, where the user
    /// wants to see the list.
    pub(crate) fn close_space_maker_elsewhere(&mut self, cx: &mut gpui::Context<Self>) {
        let elsewhere = match &self.native_sidebar.space_start.maker {
            Some(maker) => maker.place != self.space_maker_place(),
            None => false,
        };
        if elsewhere {
            self.close_space_maker(cx);
        }
    }

    fn close_space_maker(&mut self, cx: &mut gpui::Context<Self>) {
        self.native_sidebar.space_start.maker = None;
        cx.notify();
    }

    fn make_space_in_place(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(maker) = &self.native_sidebar.space_start.maker else {
            return;
        };
        if !maker.ready(cx) {
            return;
        }
        let name = maker.input.read(cx).value().to_string();
        let members: Vec<(SpaceMemberKind, String)> = maker
            .rows
            .iter()
            .filter(|row| row.ticked)
            .map(|row| (row.row.kind, row.row.id.clone()))
            .collect();
        let look = maker.look;
        if self.gx_store_make_space(&name, look, &members, cx) {
            self.native_sidebar.space_start.maker = None;
            answers::note_started_here(self.native_sidebar.space_start.projects);
            // The names beside the icons and the star follow that answer.
            self.gx_store_sidebar_state_changed(cx);
            cx.refresh_windows();
        }
    }

    /// The Space being made, for the list's place.
    pub(in super::super) fn render_open_space_maker(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let maker = self.native_sidebar.space_start.maker.as_ref()?;
        Some(self.render_space_maker(maker, appearance, cx))
    }

    fn render_space_maker(
        &self,
        maker: &SpaceMaker,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let ready = maker.ready(cx);
        let (icon, color) = maker.look;
        let color = space_ink(color, appearance.light);
        let rows: Vec<AnyElement> = maker
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| self.render_space_maker_row(index, row, color, appearance, cx))
            .collect();
        v_flex()
            .id("native-sidebar-space-maker")
            .role(gpui::Role::Group)
            .aria_label(tr("New Space"))
            .w_full()
            .flex_1()
            .min_h_0()
            .pl(px(insets.left))
            .pr(px(insets.right))
            .on_action(cx.listener(|app, _: &Escape, _, cx| {
                cx.stop_propagation();
                app.close_space_maker(cx);
            }))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap(px(8.0 * scale))
                    .child(
                        gpui::svg()
                            .flex_shrink_0()
                            .path(gpui_sidebar_command_icon_asset_path(Some(icon)))
                            .size(px(16.0 * scale))
                            .text_color(color),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            // The field's own right-click menu opens (window/text_field_menu.rs).
                            .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| {
                                cx.stop_propagation()
                            })
                            .child(Input::new(&maker.input).h(px(30.0 * scale))),
                    ),
            )
            .when(!rows.is_empty(), |column| {
                column
                    .child(
                        div()
                            .flex_shrink_0()
                            .mt(px(14.0 * scale))
                            .mb(px(4.0 * scale))
                            .text_size(px(12.0 * scale))
                            .text_color(appearance.muted)
                            .child(tr("Which projects go in?")),
                    )
                    .child(
                        v_flex()
                            .id("native-sidebar-space-maker-list")
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&maker.scroll)
                            .children(rows),
                    )
            })
            .child(
                h_flex()
                    .flex_shrink_0()
                    .mt(px(12.0 * scale))
                    .mb(px(8.0 * scale))
                    .gap(px(6.0 * scale))
                    .child(
                        super::super::github_star::card_button(
                            "native-sidebar-space-maker-make",
                            tr("Make Space"),
                            None,
                            true,
                            appearance,
                        )
                        .role(gpui::Role::Button)
                        .aria_label(tr("Make Space"))
                        .when(!ready, |button| button.opacity(0.45).cursor_default())
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.make_space_in_place(cx);
                        }))
                        .map(|button| {
                            self.sidebar_focus_stop(
                                button,
                                "space-maker:make",
                                SidebarStopPlace::Fixed,
                                appearance,
                                cx,
                            )
                        }),
                    )
                    .child(
                        super::super::github_star::card_button(
                            "native-sidebar-space-maker-cancel",
                            tr("Cancel"),
                            None,
                            false,
                            appearance,
                        )
                        .role(gpui::Role::Button)
                        .aria_label(tr("Cancel"))
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.close_space_maker(cx);
                        }))
                        .map(|button| {
                            self.sidebar_focus_stop(
                                button,
                                "space-maker:cancel",
                                SidebarStopPlace::Fixed,
                                appearance,
                                cx,
                            )
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_space_maker_row(
        &self,
        index: usize,
        row: &MakerRow,
        color: gpui::Hsla,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let title = crate::app::screenshot_mode::masked_string(row.row.title.clone());
        let mark = match row.row.kind {
            SpaceMemberKind::Project => {
                project_icon_element(row.mark.as_ref(), &row.row.title, appearance.light, scale)
            }
            SpaceMemberKind::Collection => {
                titlebar_svg_icon("titlebar/folders.svg", 16.0 * scale, appearance.muted)
                    .into_any_element()
            }
        };
        // What a group brings, and where a project is now, which it leaves.
        let note = match (&row.row.in_space, row.row.kind) {
            (Some(space), _) => Some(crate::app::screenshot_mode::masked_string(space.clone())),
            (None, SpaceMemberKind::Collection) => Some(row.row.projects.to_string()),
            (None, SpaceMemberKind::Project) => None,
        };
        h_flex()
            .id(("native-sidebar-space-maker-row", index))
            .role(gpui::Role::CheckBox)
            .aria_label(title.clone())
            .aria_toggled(crate::app::window::native_modal_kit::a11y_toggled(
                row.ticked,
            ))
            .flex_shrink_0()
            .w_full()
            .h(px(30.0 * scale))
            .px(px(4.0 * scale))
            .gap(px(8.0 * scale))
            .rounded(px(super::super::appearance::SIDEBAR_ROW_RADIUS * scale))
            .cursor_pointer()
            .hover(|line| line.bg(appearance.hover))
            .child(
                h_flex()
                    .flex_shrink_0()
                    .size(px(16.0 * scale))
                    .justify_center()
                    .rounded(px(4.0 * scale))
                    .border_1()
                    .map(|tick| match row.ticked {
                        true => tick.bg(color).border_color(color).child(titlebar_svg_icon(
                            "titlebar/check.svg",
                            12.0 * scale,
                            gpui::white(),
                        )),
                        false => tick.border_color(appearance.foreground.opacity(0.35)),
                    }),
            )
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.0 * scale))
                    .font_weight(FontWeight::LIGHT)
                    .child(title),
            )
            .children(note.map(|note| {
                div()
                    .flex_shrink_0()
                    .max_w(px(80.0 * scale))
                    .truncate()
                    .text_size(px(11.5 * scale))
                    .text_color(appearance.muted)
                    .child(note)
            }))
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if let Some(maker) = &mut app.native_sidebar.space_start.maker
                    && let Some(row) = maker.rows.get_mut(index)
                {
                    row.ticked = !row.ticked;
                    cx.notify();
                }
            }))
            .map(|line| {
                self.sidebar_focus_stop(
                    line,
                    format!("space-maker:{index}"),
                    SidebarStopPlace::Fixed,
                    appearance,
                    cx,
                )
            })
            .into_any_element()
    }
}

/// A Space's colour as its tab draws it (selectors.rs).
fn space_ink(color: &str, light: bool) -> gpui::Hsla {
    let shown = crate::app::window::space_editor_modal::space_display_color(color, light);
    u32::from_str_radix(shown.trim_start_matches('#'), 16)
        .map(|value| gpui::rgb(value).into())
        .unwrap_or(gpui::white())
}
