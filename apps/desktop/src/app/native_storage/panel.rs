//! The panel beside the map: the disk's free space (and what the marks would add), Ghostex's own
//! space first (worktrees, build output in them, test copies, agent temp folders), disktree's
//! "Worth a look", and the Review button.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div, px,
    relative,
};
use gpui_component::{h_flex, v_flex};

use super::format;
use super::model::{ComputerData, Mark, StoragePage};
use crate::app::window::native_modal_kit::{
    ModalButtonTone, ModalPalette, hsla, modal_action_button, modal_icon,
};
use ghostex_gx_protocol::storage_component::SpaceKind;

const PANEL_WIDTH: f32 = 300.0;

impl StoragePage {
    pub(super) fn render_panel(
        &self,
        p: &ModalPalette,
        data: &ComputerData,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self.computer_name(&self.selected);
        let marked = data.marked_bytes();
        let count = data.counted_marks().len();
        let review_label = if count == 0 {
            "Review marked".to_string()
        } else {
            format!("Review {count} marked \u{b7} {}", format::bytes(marked))
        };
        let review = modal_action_button(
            p,
            "storage-review",
            review_label,
            None,
            ModalButtonTone::Primary,
            count == 0,
            |this: &mut Self, _window, cx| this.open_review(cx),
            cx,
        );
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
                    .child(disk_section(p, data, &name, marked))
                    .child(rule(p))
                    .child(self.space_section(p, data, cx))
                    .when(
                        data.scan()
                            .is_some_and(|scan| !scan.worth_a_look.is_empty()),
                        |this| this.child(rule(p)).child(self.worth_section(p, data, cx)),
                    ),
            )
            .child(div().px(px(14.0)).pb(px(12.0)).pt(px(4.0)).child(review))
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
                for item in &group.items {
                    let path = item.path.clone();
                    let checked = data.marks.contains_key(&item.path);
                    let mark = Mark {
                        title: item.title.clone(),
                        detail: item.detail.clone(),
                        bytes: item.bytes,
                        space_item: true,
                        worktree: matches!(
                            item.kind,
                            SpaceKind::MergedWorktree
                                | SpaceKind::IdleWorktree
                                | SpaceKind::KeptWorktree
                        ),
                        live_pages: item.kind == SpaceKind::LivePages,
                        removable: item.removable,
                    };
                    let row = h_flex()
                        .id(SharedString::from(format!("storage-item-{}", item.path)))
                        .pl(px(20.0))
                        .gap(px(8.0))
                        .items_start()
                        .child(check(p, checked, !item.removable))
                        .child(two_lines(p, item.title.clone(), item.detail.clone()))
                        .child(size_text(
                            p,
                            sized(space.sized || item.kind == SpaceKind::LivePages, item.bytes),
                        ));
                    list = list.child(if item.removable {
                        row.cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                this.toggle_path_mark(path.clone(), mark.clone(), cx)
                            }))
                            .into_any_element()
                    } else {
                        row.opacity(0.7).into_any_element()
                    });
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
            for finding in scan.worth_a_look.iter().take(8) {
                let shown = finding
                    .path
                    .strip_prefix(home.trim_end_matches(separator))
                    .map(|rest| rest.trim_start_matches(separator).to_string())
                    .filter(|rest| !rest.is_empty())
                    .unwrap_or_else(|| finding.path.clone());
                let checked = data.marks.contains_key(&finding.path);
                let path = finding.path.clone();
                let mark = Mark {
                    title: shown.clone(),
                    detail: finding.detail.clone(),
                    bytes: finding.bytes,
                    space_item: false,
                    worktree: false,
                    live_pages: false,
                    removable: true,
                };
                list = list.child(
                    h_flex()
                        .id(SharedString::from(format!(
                            "storage-finding-{}",
                            finding.path
                        )))
                        .gap(px(8.0))
                        .items_start()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.toggle_path_mark(path.clone(), mark.clone(), cx)
                        }))
                        .child(check(p, checked, false))
                        .child(two_lines(p, shown, finding.detail.clone()))
                        .child(size_text(p, format::bytes(finding.bytes))),
                );
            }
        }
        v_flex()
            .gap(px(8.0))
            .child(caption(p, "Worth a look", None))
            .child(list)
            .into_any_element()
    }
}

fn disk_section(p: &ModalPalette, data: &ComputerData, name: &str, marked: u64) -> AnyElement {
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
    let gain = marked.min(used);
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
                .child(div().h_full().w(relative(used_share)).bg(hsla(p.muted)))
                .child(
                    div()
                        .h_full()
                        .w(relative(gain_share))
                        .bg(hsla(p.destructive).opacity(0.85)),
                ),
        )
        // Always there, so the first mark doesn't push the panel's rows down under the pointer.
        .child(
            h_flex()
                .justify_between()
                .text_size(px(12.0))
                .text_color(hsla(p.muted))
                .child(if marked > 0 {
                    "After marks"
                } else {
                    "Mark folders to see what you'd get back"
                })
                .when(marked > 0, |this| {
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

/// The marked box beside a panel row: filled red with a tick while marked, empty and faint when
/// the row can't be marked.
pub(super) fn check(p: &ModalPalette, checked: bool, disabled: bool) -> AnyElement {
    let on = hsla(p.destructive);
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
