//! What the Storage page draws: the top bar (title, computer dropdown, path, Size/Files/Age,
//! Rescan), the line under it (totals and legend, or a scan's progress), the map beside its panel,
//! the bar under them, and over it all the review dialog. A computer whose scanner is missing shows the
//! Install card instead of the map.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Window, div, pattern_slash, px,
};
use gpui_component::{h_flex, v_flex};

use super::colors::{LEGEND, MapColors};
use super::format;
use super::menu::selection_label;
use super::model::{ComputerData, InstallPhase, MapMetric, ScanPhase, StoragePage};
use crate::app::helpers::workspace_column_background;
use crate::app::native_sidebar::menus::record_menu_owner;
use crate::app::window::native_modal_kit::{
    ModalButtonTone, ModalPalette, ModalSegmentedItem, hsla, modal_action_button, modal_icon,
    modal_segmented_control,
};
use crate::app::window::settings_modal::fields::{
    ComputerDropdownLook, ComputerOption, computer_dropdown,
};
use crate::app::window::settings_modal::palette::SettingsPalette;

impl StoragePage {
    fn palette(&self, cx: &gpui::App) -> ModalPalette {
        match self.app.upgrade() {
            Some(app) => app.read(cx).gpui_native_panel_palette(),
            None => {
                ModalPalette::resolve(crate::app::helpers::chrome_uses_light_appearance(), None)
            }
        }
    }

    fn render_top(
        &self,
        p: &ModalPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut bar = h_flex()
            .flex_shrink_0()
            .gap(px(10.0))
            .px(px(12.0))
            .py(px(8.0))
            .items_center()
            .border_b_1()
            .border_color(hsla(p.hairline))
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child("Storage"),
            );
        if self.computers.len() > 1 {
            let options = self
                .computers
                .iter()
                .map(|computer| ComputerOption {
                    id: computer.id.clone(),
                    name: computer.name.clone(),
                    icon: Some(computer.icon),
                    this_computer: computer.id == "local",
                    unavailable: None,
                })
                .collect();
            bar = bar.child(computer_dropdown(
                &SettingsPalette::resolve(p),
                "storage-computers",
                options,
                &self.selected,
                ComputerDropdownLook::default(),
                |this: &mut Self, id, _window, cx| this.select(id, cx),
                window,
                cx,
            ));
        }
        bar = bar.child(self.render_crumbs(p, cx));
        bar = bar.child(div().flex_1());
        let installed = self.current().and_then(ComputerData::installed) == Some(true);
        if installed {
            let metric_items = [
                ModalSegmentedItem {
                    icon: None,
                    label: "Size",
                },
                ModalSegmentedItem {
                    icon: None,
                    label: "Files",
                },
                ModalSegmentedItem {
                    icon: None,
                    label: "Age",
                },
            ];
            let selected = MapMetric::ALL
                .iter()
                .position(|metric| *metric == self.metric)
                .unwrap_or(0);
            let scanning = self
                .current()
                .is_some_and(|data| matches!(data.phase, ScanPhase::Scanning(_)));
            bar = bar
                .child(
                    div()
                        .flex_shrink_0()
                        .w(px(210.0))
                        .child(modal_segmented_control(
                            p,
                            "storage-metric",
                            &metric_items,
                            selected,
                            |this: &mut Self, index, _window, cx| {
                                this.set_metric(MapMetric::ALL[index], cx)
                            },
                            cx,
                        )),
                )
                .child(
                    h_flex()
                        .flex_shrink_0()
                        .w(px(108.0))
                        .child(modal_action_button(
                            p,
                            "storage-rescan",
                            if scanning {
                                "Scanning\u{2026}"
                            } else {
                                "Rescan"
                            },
                            Some(
                                modal_icon("titlebar/refresh.svg", 14.0, p.foreground)
                                    .into_any_element(),
                            ),
                            ModalButtonTone::Neutral,
                            scanning,
                            |this: &mut Self, _window, cx| this.rescan(cx),
                            cx,
                        )),
                );
        }
        bar.into_any_element()
    }

    /// The folder on screen as a path; a part opens that folder.
    fn render_crumbs(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let Some((_, path)) = self.current().and_then(ComputerData::view_node) else {
            return div().into_any_element();
        };
        let separator = self.current().map(ComputerData::separator).unwrap_or('/');
        let parts: Vec<&str> = path
            .split(separator)
            .filter(|part| !part.is_empty())
            .collect();
        let mut row = h_flex()
            .min_w_0()
            .flex_shrink_1()
            .gap(px(5.0))
            .items_center()
            // Too long for a narrow window, the path loses its start, not the folder on screen.
            .justify_end()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(13.0));
        let starts_at_root = path.starts_with(separator);
        let mut so_far = if starts_at_root {
            separator.to_string()
        } else {
            String::new()
        };
        if starts_at_root {
            row = row.child(crumb(
                p,
                "root".into(),
                separator.to_string(),
                so_far.clone(),
                parts.is_empty(),
                cx,
            ));
        }
        for (index, part) in parts.iter().enumerate() {
            if !so_far.is_empty() && !so_far.ends_with(separator) {
                so_far.push(separator);
            }
            so_far.push_str(part);
            let last = index + 1 == parts.len();
            // The root crumb is the separator itself, so the first folder follows it directly.
            if index > 0 {
                row = row.child(
                    div()
                        .text_color(hsla(p.muted).opacity(0.6))
                        .child(separator.to_string()),
                );
            }
            row = row.child(crumb(
                p,
                format!("crumb-{index}"),
                part.to_string(),
                so_far.clone(),
                last,
                cx,
            ));
        }
        row.into_any_element()
    }

    /// Opens `path` from the path bar: inside the scan on screen, else as its own scan.
    pub(super) fn go_to(&mut self, path: String, cx: &mut Context<Self>) {
        self.moves += 1;
        let Some(data) = self.current() else {
            return;
        };
        let separator = data.separator();
        if let Some(crumbs) = data
            .scan()
            .and_then(|scan| super::model::crumbs_to(scan, &path, separator))
        {
            self.current_mut().crumbs = crumbs;
            self.hovered = None;
            cx.notify();
        } else {
            self.scan_root(path, false, cx);
        }
    }

    /// Totals and legend, or how far a scan got.
    fn render_sub(&self, p: &ModalPalette, colors: MapColors, data: &ComputerData) -> AnyElement {
        let mut line = h_flex()
            .flex_shrink_0()
            .gap(px(14.0))
            .px(px(12.0))
            .py(px(6.0))
            .items_center()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_size(px(12.0))
            .text_color(hsla(p.muted));
        if let ScanPhase::Scanning(progress) = &data.phase {
            line = line.child(progress_text(progress.as_ref()));
            return line.into_any_element();
        }
        if let Some((node, _)) = data.view_node() {
            line = line.child(format!(
                "{} \u{b7} {}",
                format::bytes(node.bytes),
                format::files(node.files)
            ));
        }
        let swatch = |fill: gpui::Hsla| {
            div()
                .flex_shrink_0()
                .size(px(9.0))
                .rounded(px(2.0))
                .bg(fill)
        };
        line = line.child(
            h_flex()
                .gap(px(5.0))
                .items_center()
                .child(
                    swatch(hsla(p.raised)).child(div().size_full().bg(pattern_slash(
                        colors.hatch,
                        1.0,
                        3.0,
                    ))),
                )
                .child("Can be won back"),
        );
        if self.metric == MapMetric::Age {
            let now = format::now_ms();
            const DAY: i64 = 86_400_000;
            for (label, days) in [
                ("This week", 1),
                ("This month", 10),
                ("Half a year", 60),
                ("This year", 200),
                ("Older", 500),
            ] {
                line = line.child(
                    h_flex()
                        .gap(px(5.0))
                        .items_center()
                        .child(swatch(colors.age_fill(now - days * DAY, now, 0)))
                        .child(label),
                );
            }
        } else {
            for (category, label) in LEGEND {
                line = line.child(
                    h_flex()
                        .gap(px(5.0))
                        .items_center()
                        .child(swatch(colors.category_accent(Some(category))))
                        .child(label),
                );
            }
        }
        line.into_any_element()
    }

    /// The bar under the map: what is selected, Clear and Remove…; else the folder under the
    /// pointer; else when the scan was made. Always there, so selecting doesn't resize the map
    /// and move its boxes under the pointer.
    fn render_footer(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let data = self.current()?;
        let scan = data.scan()?;
        let count = data.counted_picks().len();
        let bar = h_flex()
            .id("storage-bar")
            .flex_shrink_0()
            .h(px(48.0))
            .gap(px(8.0))
            .px(px(12.0))
            .items_center()
            .border_t_1()
            .border_color(hsla(p.hairline))
            .whitespace_nowrap();
        let words = |text: String| {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .text_ellipsis()
                .child(text)
        };
        if count > 0 {
            let button = |child: AnyElement| h_flex().flex_shrink_0().w(px(96.0)).child(child);
            return Some(
                bar.child(
                    words(selection_label(count, data.picked_bytes()))
                        .text_size(px(13.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(hsla(p.foreground)),
                )
                .child(button(modal_action_button(
                    p,
                    "storage-clear",
                    "Clear",
                    None,
                    ModalButtonTone::Neutral,
                    false,
                    |this: &mut Self, _window, cx| {
                        this.clear_selection(cx);
                    },
                    cx,
                )))
                .child(button(modal_action_button(
                    p,
                    "storage-remove",
                    "Remove\u{2026}",
                    None,
                    ModalButtonTone::Primary,
                    false,
                    |this: &mut Self, _window, cx| this.open_review(this.selection(), cx),
                    cx,
                )))
                .into_any_element(),
            );
        }
        let hovered = self
            .hovered
            .and_then(|index| self.tiles.get(index))
            .and_then(|tile| Some((tile, data.path_of(&tile.crumbs)?)));
        let text = match hovered {
            // "12 more": the folder they are in, and what they take together.
            Some((tile, path)) if tile.others.is_some() => format!(
                "{} \u{b7} {} \u{b7} {}",
                crate::app::screenshot_mode::masked_string(path),
                tile.name,
                format::bytes(tile.bytes),
            ),
            Some((tile, path)) => format!(
                "{} \u{b7} {} \u{b7} {}",
                crate::app::screenshot_mode::masked_string(path),
                format::bytes(tile.bytes),
                format::files(tile.files),
            ),
            None => format!(
                "Scanned {}, took {}",
                format::ago(scan.scanned_at_ms),
                format::elapsed(scan.elapsed_ms)
            ),
        };
        Some(
            bar.child(words(text).text_size(px(12.0)).text_color(hsla(p.muted)))
                .into_any_element(),
        )
    }

    /// The line after a removal: what came back and what stayed.
    fn render_outcome(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        let outcome = self.outcome.as_ref()?;
        let name = self.computer_name(&outcome.computer);
        let mut text = format!("Freed {} on {name}.", format::freed(outcome.freed));
        if outcome.trashed {
            text.push_str(" It comes back once the Trash is emptied.");
        }
        if !outcome.kept.is_empty() {
            let kept: Vec<String> = outcome
                .kept
                .iter()
                .take(3)
                .map(|refused| {
                    // A project's Live pages have a name in place of a folder.
                    let name = match refused.path.starts_with("live-pages") {
                        true => "Live pages",
                        false => (refused.path.rsplit(['/', '\\']).next()).unwrap_or(&refused.path),
                    };
                    format!("{name} ({})", refused.reason)
                })
                .collect();
            text.push_str(&format!(" Kept: {}.", kept.join(", ")));
        }
        Some(
            h_flex()
                .flex_shrink_0()
                .mx(px(12.0))
                .mt(px(8.0))
                .px(px(12.0))
                .py(px(7.0))
                .gap(px(10.0))
                .items_center()
                .rounded(px(8.0))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.panel))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(13.0))
                        .text_color(hsla(p.foreground))
                        .child(text),
                )
                .child(
                    div()
                        .id("storage-outcome-close")
                        .flex_shrink_0()
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.outcome = None;
                            cx.notify();
                        }))
                        .child(modal_icon("titlebar/x.svg", 14.0, p.muted)),
                )
                .into_any_element(),
        )
    }

    /// What fills the page under the bars: the map and its panel, or a card that says why not.
    fn render_body(
        &mut self,
        p: &ModalPalette,
        colors: MapColors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = self.computer_name(&self.selected);
        let Some(data) = self.current() else {
            return center(note(p, format!("Reading {name}\u{2026}")));
        };
        match &data.state {
            None => return center(note(p, format!("Reading {name}\u{2026}"))),
            Some(Err(error)) => {
                return center(self.retry_card(p, error.clone(), cx));
            }
            Some(Ok(state)) if !state.installed => {
                return center(self.install_card(p, &name, cx));
            }
            Some(Ok(_)) => {}
        }
        if data.scan().is_none() {
            return match &data.phase {
                ScanPhase::Failed(error) => center(self.retry_card(p, error.clone(), cx)),
                ScanPhase::NotInstalled => center(self.install_card(p, &name, cx)),
                ScanPhase::Scanning(progress) => center(
                    v_flex()
                        .gap(px(6.0))
                        .items_center()
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(hsla(p.foreground))
                                .child(format!("Scanning {name}\u{2026}")),
                        )
                        .child(
                            div()
                                .max_w(px(520.0))
                                .text_size(px(12.0))
                                .text_color(hsla(p.muted))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(progress_text(progress.as_ref())),
                        )
                        .into_any_element(),
                ),
                _ => center(note(p, format!("Reading {name}\u{2026}"))),
            };
        }
        let sub = self.render_sub(p, colors, data);
        let failed = match &data.phase {
            ScanPhase::Failed(error) => Some(error.clone()),
            _ => None,
        };
        let map = self.render_map(colors, cx);
        let data = self.current().expect("read above");
        let panel = self.render_panel(p, data, cx);
        v_flex()
            .flex_1()
            .min_h_0()
            .child(sub)
            .children(failed.map(|error| {
                div()
                    .px(px(12.0))
                    .pb(px(4.0))
                    .text_size(px(12.0))
                    .text_color(hsla(p.destructive))
                    .child(crate::app::screenshot_mode::masked_string(error))
            }))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .pl(px(12.0))
                            .pr(px(6.0))
                            .pb(px(8.0))
                            .child(map),
                    )
                    .child(panel),
            )
            .into_any_element()
    }

    fn install_card(&self, p: &ModalPalette, name: &str, cx: &mut Context<Self>) -> AnyElement {
        let install = self
            .current()
            .map(|data| data.install.clone())
            .unwrap_or_default();
        let installable = match self.current().and_then(|data| data.state.as_ref()) {
            Some(Ok(state)) => state.installable,
            _ => true,
        };
        let status = match &install {
            InstallPhase::None if !installable => {
                Some("This build of Ghostex has no Storage scanner for that computer.".to_string())
            }
            InstallPhase::None => None,
            InstallPhase::Asking => Some("Asking\u{2026}".to_string()),
            InstallPhase::Waiting => {
                Some("Approve on this computer or your phone to install Storage.".to_string())
            }
            InstallPhase::Working(phase) if phase == "downloading" => {
                Some("Downloading the scanner\u{2026}".to_string())
            }
            InstallPhase::Working(_) => Some("Installing the scanner\u{2026}".to_string()),
            InstallPhase::Failed(error) => Some(format!("Couldn't install Storage. {error}")),
        };
        let busy = matches!(
            install,
            InstallPhase::Asking | InstallPhase::Waiting | InstallPhase::Working(_)
        );
        v_flex()
            .id("storage-install-card")
            .w(px(440.0))
            .max_w_full()
            .p(px(20.0))
            .gap(px(10.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .child(modal_icon("titlebar/database.svg", 22.0, p.muted))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(format!("Storage isn't installed on {name}")),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(19.0))
                    .text_color(hsla(p.muted))
                    .child("Install its disk scanner there to see what fills its disk. It downloads a few MB, and you approve it first."),
            )
            .children(status.map(|status| {
                div()
                    .text_size(px(12.0))
                    .text_color(hsla(if matches!(install, InstallPhase::Failed(_)) {
                        p.destructive
                    } else {
                        p.muted
                    }))
                    .child(status)
            }))
            .child(h_flex().w(px(120.0)).child(modal_action_button(
                p,
                "storage-install",
                if busy { "Installing\u{2026}" } else { "Install" },
                None,
                ModalButtonTone::Primary,
                busy || !installable,
                |this: &mut Self, _window, cx| this.install(cx),
                cx,
            )))
            .into_any_element()
    }

    fn retry_card(&self, p: &ModalPalette, error: String, cx: &mut Context<Self>) -> AnyElement {
        v_flex()
            .w(px(440.0))
            .max_w_full()
            .gap(px(10.0))
            .items_center()
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(crate::app::screenshot_mode::masked_string(error)),
            )
            .child(h_flex().w(px(120.0)).child(modal_action_button(
                p,
                "storage-retry",
                "Try again",
                None,
                ModalButtonTone::Neutral,
                false,
                |this: &mut Self, _window, cx| this.load(false, cx),
                cx,
            )))
            .into_any_element()
    }

    /// Escape closes the review, then clears the selection, then goes up, then leaves the page.
    /// Backspace goes up and Enter opens the folder under the pointer (both named in the right
    /// click menu). No letter does anything (CDXC:Storage 2026-12-27 in selection.rs).
    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if modifiers.platform || modifiers.control || modifiers.alt || modifiers.function {
            return;
        }
        match keystroke.key.as_str() {
            "escape" => {
                cx.stop_propagation();
                if let Some(review) = self.review.as_ref() {
                    if review.busy.is_none() {
                        self.review = None;
                        cx.notify();
                    }
                    return;
                }
                if self.clear_selection(cx) {
                    return;
                }
                if !self.up(cx) {
                    let app = self.app.clone();
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| app.leave_storage_page(cx));
                    });
                }
            }
            _ if self.review.is_some() => {}
            "backspace" => {
                cx.stop_propagation();
                self.up(cx);
            }
            "enter" => {
                let folder = (self.hovered)
                    .and_then(|index| self.tiles.get(index))
                    .and_then(|tile| self.folder_to_open(tile));
                if let Some(crumbs) = folder {
                    cx.stop_propagation();
                    self.open(crumbs, cx);
                }
            }
            _ => {}
        }
    }
}

impl Render for StoragePage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let colors = MapColors::new(p.light, workspace_column_background(), hsla(p.foreground));
        let top = self.render_top(&p, window, cx);
        let outcome = self.render_outcome(&p, cx);
        let body = self.render_body(&p, colors, cx);
        let footer = self.render_footer(&p, cx);
        let review = self.render_review(&p, cx);
        // The takeover's column (claude_web/column.rs) already sits below the window's floating
        // header and over the window's own art, so the page draws no backdrop of its own.
        let page = div()
            .id("storage-page")
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(workspace_column_background())
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(top)
            .children(outcome)
            .child(body)
            .children(footer)
            .children(review);
        gpui_component::ElementExt::on_prepaint(page, record_menu_owner(&self.page_bounds))
    }
}

fn crumb(
    p: &ModalPalette,
    id: String,
    label: String,
    path: String,
    last: bool,
    cx: &mut Context<StoragePage>,
) -> AnyElement {
    div()
        .id(SharedString::from(format!("storage-{id}")))
        .flex_shrink_0()
        .text_color(hsla(if last { p.foreground } else { p.muted }))
        .when(last, |this| this.font_weight(FontWeight::MEDIUM))
        .when(!last, |this| {
            this.cursor_pointer()
                .hover(|this| this.text_color(hsla(p.foreground)))
                .on_click(
                    cx.listener(move |this, _: &ClickEvent, _, cx| this.go_to(path.clone(), cx)),
                )
        })
        .child(label)
        .into_any_element()
}

fn progress_text(
    progress: Option<&ghostex_gx_protocol::storage_component::ScanProgress>,
) -> String {
    match progress {
        None => "Scanning\u{2026}".to_string(),
        Some(progress) => {
            let mut text = format!(
                "Scanning\u{2026} {} \u{b7} {}",
                format::files(progress.files),
                format::bytes(progress.bytes)
            );
            if let Some(path) = &progress.path {
                text.push_str(&format!(" \u{b7} {path}"));
            }
            text
        }
    }
}

fn note(p: &ModalPalette, text: String) -> AnyElement {
    div()
        .text_size(px(13.0))
        .text_color(hsla(p.muted))
        .child(text)
        .into_any_element()
}

fn center(child: AnyElement) -> AnyElement {
    v_flex()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .p(px(20.0))
        .child(child)
        .into_any_element()
}
