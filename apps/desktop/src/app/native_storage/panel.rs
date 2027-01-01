//! The panel beside the map: the disk's free space (and what removing the selection would add), Ghostex's own
//! space first (worktrees, build output in them, test copies, agent temp folders), disktree's
//! "Worth a look". A row is ticked by a click, a stretch of rows with Shift; right click has the rest.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, MouseDownEvent, ParentElement as _, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled as _, div, px, relative,
};
use gpui_component::{h_flex, v_flex};

use super::format;
use super::model::{ComputerData, Pick, StoragePage};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, modal_icon};
use ghostex_gx_protocol::storage_component::{SpaceItem, SpaceKind};

const PANEL_WIDTH: f32 = 300.0;

impl StoragePage {
    pub(super) fn render_panel(
        &self,
        p: &ModalPalette,
        data: &ComputerData,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self.computer_name(&self.selected);
        let picked = data.picked_bytes();
        v_flex()
            .w(px(PANEL_WIDTH))
            .flex_shrink_0()
            .h_full()
            .border_l_1()
            .border_color(hsla(p.hairline))
            .child(
                v_flex()
                    .id("storage-panel-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(14.0))
                    .py(px(12.0))
                    .gap(px(12.0))
                    .child(disk_section(p, data, &name, picked))
                    .child(rule(p))
                    .child(self.space_section(p, data, cx))
                    .when(
                        data.scan()
                            .is_some_and(|scan| !scan.worth_a_look.is_empty()),
                        |this| this.child(rule(p)).child(self.worth_section(p, data, cx)),
                    ),
            )
            .into_any_element()
    }

    fn space_section(
        &self,
        p: &ModalPalette,
        data: &ComputerData,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(space) = data.space.as_ref() else {
            return v_flex()
                .gap(px(6.0))
                .child(caption(p, "Ghostex space", None))
                .child(muted_line(p, "Reading\u{2026}"))
                .into_any_element();
        };
        let total: u64 = space.groups.iter().map(|group| group.bytes).sum();
        let mut list = v_flex().gap(px(8.0));
        if space.groups.iter().all(|group| group.items.is_empty()) {
            list = list.child(muted_line(p, "Nothing Ghostex left behind."));
        }
        for group in &space.groups {
            if group.items.is_empty() {
                continue;
            }
            let open = self.open_groups.contains(&group.id);
            let removable = group.items.iter().filter(|item| item.removable).count();
            let subtitle = if removable == group.items.len() {
                format!("{} can go", removable)
            } else {
                format!("{} of {} can go", removable, group.items.len())
            };
            let group_id = group.id.clone();
            list = list.child(
                h_flex()
                    .id(SharedString::from(format!("storage-group-{}", group.id)))
                    .gap(px(8.0))
                    .items_start()
                    .cursor_pointer()
                    .rounded(px(6.0))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        if !this.open_groups.remove(&group_id) {
                            this.open_groups.insert(group_id.clone());
                        }
                        cx.notify();
                    }))
                    .child(
                        modal_icon(
                            if open {
                                "titlebar/chevron-down.svg"
                            } else {
                                "titlebar/chevron-right.svg"
                            },
                            12.0,
                            p.muted,
                        )
                        .mt(px(3.0))
                        .flex_shrink_0(),
                    )
                    .child(two_lines(
                        p,
                        format!("{} ({})", group.title, group.items.len()),
                        subtitle,
                    ))
                    .child(size_text(
                        p,
                        sized(space.sized || group.id == "livePages", group.bytes),
                    )),
            );
            if open {
                let picks: Rc<Vec<_>> = Rc::new(group.items.iter().map(space_pick).collect());
                for (index, item) in group.items.iter().enumerate() {
                    let row = h_flex()
                        .id(SharedString::from(format!("storage-item-{}", item.path)))
                        .pl(px(20.0))
                        .gap(px(8.0))
                        .items_start()
                        .child(check(p, data.covered(&item.path), !item.removable))
                        .child(two_lines(p, item.title.clone(), item.detail.clone()))
                        .child(size_text(
                            p,
                            sized(space.sized || item.kind == SpaceKind::LivePages, item.bytes),
                        ))
                        .when(!item.removable, |row| row.opacity(0.7));
                    list = list.child(pressable(row, picks.clone(), index, cx));
                }
            }
        }
        v_flex()
            .gap(px(8.0))
            .child(caption(p, "Ghostex space", Some(sized(space.sized, total))))
            .child(list)
            .into_any_element()
    }

    fn worth_section(
        &self,
        p: &ModalPalette,
        data: &ComputerData,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let home = match &data.state {
            Some(Ok(state)) => state.home.clone(),
            _ => String::new(),
        };
        let separator = data.separator();
        let mut list = v_flex().gap(px(8.0));
        if let Some(scan) = data.scan() {
            let picks: Rc<Vec<_>> = Rc::new(
                scan.worth_a_look
                    .iter()
                    .take(8)
                    .map(|finding| {
                        let title = finding
                            .path
                            .strip_prefix(home.trim_end_matches(separator))
                            .map(|rest| rest.trim_start_matches(separator).to_string())
                            .filter(|rest| !rest.is_empty())
                            .unwrap_or_else(|| finding.path.clone());
                        let pick = Pick {
                            title,
                            detail: finding.detail.clone(),
                            bytes: finding.bytes,
                            space_item: false,
                            worktree: false,
                            live_pages: false,
                            removable: true,
                        };
                        (finding.path.clone(), pick)
                    })
                    .collect(),
            );
            for (index, (path, pick)) in picks.iter().enumerate() {
                let row = h_flex()
                    .id(SharedString::from(format!("storage-finding-{path}")))
                    .gap(px(8.0))
                    .items_start()
                    .child(check(p, data.covered(path), false))
                    .child(two_lines(p, pick.title.clone(), pick.detail.clone()))
                    .child(size_text(p, format::bytes(pick.bytes)));
                list = list.child(pressable(row, picks.clone(), index, cx));
            }
        }
        v_flex()
            .gap(px(8.0))
            .child(caption(p, "Worth a look", None))
            .child(list)
            .into_any_element()
    }
}

/// A Ghostex space item as something to select.
fn space_pick(item: &SpaceItem) -> (String, Pick) {
    let pick = Pick {
        title: item.title.clone(),
        detail: item.detail.clone(),
        bytes: item.bytes,
        space_item: true,
        worktree: matches!(
            item.kind,
            SpaceKind::MergedWorktree | SpaceKind::IdleWorktree | SpaceKind::KeptWorktree
        ),
        live_pages: item.kind == SpaceKind::LivePages,
        removable: item.removable,
    };
    (item.path.clone(), pick)
}

/// `row` as line `index` of the panel list `picks`: a click ticks it, right click opens its menu.
fn pressable(
    row: Stateful<Div>,
    picks: Rc<Vec<(String, Pick)>>,
    index: usize,
    cx: &mut Context<StoragePage>,
) -> AnyElement {
    let clicked = picks.clone();
    row.when(picks[index].1.removable, |row| {
        row.cursor_pointer()
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.press_row(&clicked[index].0, &clicked, event.modifiers(), cx)
            }))
    })
    .on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
            cx.stop_propagation();
            let (path, pick) = picks[index].clone();
            this.row_menu(path, pick, event.position, window, cx);
        }),
    )
    .into_any_element()
}

fn disk_section(p: &ModalPalette, data: &ComputerData, name: &str, picked: u64) -> AnyElement {
    let volume = data
        .scan()
        .map(|scan| scan.volume.clone())
        .or_else(|| match &data.state {
            Some(Ok(state)) => Some(state.volume.clone()),
            _ => None,
        })
        .unwrap_or_default();
    let total = volume.total_bytes.max(1);
    let used = total.saturating_sub(volume.free_bytes);
    let gain = picked.min(used);
    let used_share = (used - gain) as f32 / total as f32;
    let gain_share = gain as f32 / total as f32;
    let free = format::bytes(volume.free_bytes);
    let (amount, unit) = free.split_once(' ').unwrap_or((free.as_str(), ""));
    v_flex()
        .gap(px(6.0))
        .child(caption(
            p,
            &format!("Disk \u{b7} {name}"),
            Some(format::bytes(volume.total_bytes)),
        ))
        .child(
            h_flex()
                .items_baseline()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(26.0))
                        .line_height(px(30.0))
                        .font_weight(FontWeight::LIGHT)
                        .text_color(hsla(p.foreground))
                        .child(amount.to_string()),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(hsla(p.muted))
                        .child(format!("{unit} free")),
                ),
        )
        .child(
            h_flex()
                .h(px(6.0))
                .w_full()
                .rounded(px(3.0))
                .overflow_hidden()
                .bg(hsla(p.raised))
                .child(
                    div()
                        .h_full()
                        .w(relative(used_share))
                        .bg(hsla(p.muted).opacity(0.7)),
                )
                .child(
                    div()
                        .h_full()
                        .w(relative(gain_share))
                        .bg(hsla(p.foreground)),
                ),
        )
        // Always there, so the first selected folder doesn't push the panel's rows down under the pointer.
        .child(
            h_flex()
                .justify_between()
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .child(if picked > 0 {
                    "After removing them"
                } else {
                    "Select folders to see what you'd get back"
                })
                .when(picked > 0, |this| {
                    this.child(format!(
                        "{} free",
                        format::bytes(volume.free_bytes.saturating_add(gain))
                    ))
                }),
        )
        .into_any_element()
}

/// "62 GB" when the scanner measured it, "—" when it can't (not installed there).
fn sized(sized: bool, bytes: u64) -> String {
    if sized {
        format::bytes(bytes)
    } else {
        "\u{2014}".to_string()
    }
}

fn caption(p: &ModalPalette, text: &str, trailing: Option<String>) -> AnyElement {
    h_flex()
        .justify_between()
        .text_size(px(11.0))
        .text_color(hsla(p.muted))
        .child(text.to_uppercase())
        .children(trailing)
        .into_any_element()
}

fn muted_line(p: &ModalPalette, text: &'static str) -> AnyElement {
    div()
        .text_size(px(12.0))
        .text_color(hsla(p.muted))
        .child(text)
        .into_any_element()
}

fn rule(p: &ModalPalette) -> AnyElement {
    div()
        .w_full()
        .h(px(1.0))
        .bg(hsla(p.hairline))
        .into_any_element()
}

fn two_lines(p: &ModalPalette, title: String, detail: String) -> AnyElement {
    v_flex()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(17.0))
                .text_color(hsla(p.foreground))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(title),
        )
        .child(
            div()
                .text_size(px(11.0))
                .line_height(px(15.0))
                .text_color(hsla(p.muted))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(detail),
        )
        .into_any_element()
}

fn size_text(p: &ModalPalette, text: String) -> AnyElement {
    div()
        .flex_shrink_0()
        .text_size(px(13.0))
        .line_height(px(17.0))
        .text_color(hsla(p.foreground))
        .child(text)
        .into_any_element()
}

/// The box beside a panel row: filled with a tick while selected, empty and faint when the row
/// can't be.
pub(super) fn check(p: &ModalPalette, checked: bool, disabled: bool) -> AnyElement {
    let on = hsla(p.foreground);
    div()
        .mt(px(2.0))
        .flex_shrink_0()
        .size(px(14.0))
        .rounded(px(3.0))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .map(|this| {
            if checked {
                this.bg(on).border_color(on)
            } else {
                this.border_color(hsla(p.muted).opacity(if disabled { 0.4 } else { 1.0 }))
            }
        })
        .when(checked, |this| {
            this.child(modal_icon("titlebar/check.svg", 10.0, p.background))
        })
        .into_any_element()
}
