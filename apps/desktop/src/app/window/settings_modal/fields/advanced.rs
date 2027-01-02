//! The Power User Flags fold at the bottom of a page: a line of muted text with a chevron that opens
//! the page's Power User Flags under it (CDXC:Settings 2026-11-27 DECISION in search.rs; it was the Advanced
//! fold of CDXC:Settings 2026-10-29). Cloud Boxes draws the same line for its older providers
//! (`plain_fold_header`), and Autopilot keeps an Advanced card (`advanced_fold_header`). The sections themselves are ordinary `settings_section`s the page appends
//! after this header while it is open. Settings > Projects draws its For every project fold with the
//! same row (`settings_fold_row`).
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::SettingsPage;
use super::icon;
use super::info::InfoIcon;
use super::row::{LIST_ITEM_ICON, ROW_GAP, ROW_MIN_HEIGHT, ROW_PADDING_X, settings_icon};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};

/// The fold row of page `tab`'s Power User Flags (`ghostex_settings_catalog::power_user_flags`): its
/// title, and the small line under it on Terminal.
///
/// CDXC:Settings 2026-12-07 DECISION:
/// User: "also i want power user flags to be just plain text with a chevron next to it to not entice people to click it. it's basically there to hide features i don't think most people would use". So the row is muted text with a small chevron after it: no card, border, fill or hover wash. Supersedes the 2026-11-27 card look (the fold itself, CDXC:Settings 2026-11-27 in search.rs, is unchanged).
pub(crate) fn power_user_flags_fold_header<V: SettingsPage>(
    p: &SettingsPalette,
    tab: super::super::model::SettingsTabId,
    open: bool,
    on_toggle: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let label = ghostex_i18n::tr(ghostex_settings_catalog::power_user_flags::SECTION_TITLE);
    let note =
        ghostex_settings_catalog::power_user_flags::fold_note(tab.id()).map(ghostex_i18n::tr);
    let id = "settings-power-user-flags-fold";
    plain_fold_header(p, id, label, note, open, on_toggle, cx)
}

/// A fold that doesn't ask to be opened: muted text with a small chevron after it, and an optional
/// small line under it. For the Power User Flags, and Cloud Boxes' older providers (CDXC:CloudBoxes
/// 2026-11-02).
pub(crate) fn plain_fold_header<V: SettingsPage>(
    p: &SettingsPalette,
    id: &'static str,
    label: &str,
    note: Option<&str>,
    open: bool,
    on_toggle: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    v_flex()
        .w_full()
        .pt(px(6.0))
        .items_start()
        .child(
            h_flex()
                .id(id)
                .aria_label(crate::app::window::native_modal_kit::tr_text(
                    label.to_string(),
                ))
                .aria_expanded(open)
                .accessibility_id(id)
                .role(gpui::Role::Button)
                .cursor_pointer()
                .on_press(cx, move |page, window, cx| on_toggle(page, window, cx))
                .gap(px(4.0))
                .py(px(4.0))
                .px(px(ROW_PADDING_X))
                .items_center()
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(17.0))
                        .text_color(hsla(p.muted))
                        .child(crate::app::window::native_modal_kit::tr_text(
                            label.to_string(),
                        )),
                )
                .child(settings_icon(
                    if open {
                        icon::CHEVRON_DOWN
                    } else {
                        icon::CHEVRON_RIGHT
                    },
                    12.0,
                    p.muted,
                )),
        )
        .children(note.map(|note| {
            div()
                .px(px(ROW_PADDING_X))
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(
                    note.to_string(),
                ))
        }))
        .into_any_element()
}

/// Autopilot's Advanced fold.
pub(crate) fn advanced_fold_header<V: SettingsPage>(
    p: &SettingsPalette,
    open: bool,
    on_toggle: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    settings_fold_row(
        p,
        FoldRow {
            about: None,
            id: "settings-advanced-fold".into(),
            label: "Advanced".into(),
            open,
            frame: FoldFrame::Card,
            trailing: None,
            held_open: None,
        },
        on_toggle,
        cx,
    )
}

/// Where a fold row sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FoldFrame {
    /// Its own bordered card (Advanced and For every project at the bottom of a page).
    Card,
    /// The header row of a hairline panel that holds the fold's sections (Settings > Updates'
    /// checks): no border of its own, a hairline under it while open.
    PanelHeader,
    /// A row of a `settings_section` card, which draws the hairlines between its rows (Settings >
    /// Permissions' log, and the services of Cloud Boxes that aren't connected).
    SectionRow,
    /// [`Self::SectionRow`] among `settings_list_item`s with an icon: the chevron is centered under
    /// the icons and the label starts where the names do.
    ListRow,
}

/// The chevron of a fold row.
const FOLD_CHEVRON: f32 = 16.0;

pub(crate) struct FoldRow {
    pub(crate) id: SharedString,
    pub(crate) label: SharedString,
    /// What it holds, behind the (i) after the label.
    pub(crate) about: Option<&'static str>,
    pub(crate) open: bool,
    pub(crate) frame: FoldFrame,
    /// Muted content at the row's right end, such as a summary of what the fold holds.
    pub(crate) trailing: Option<AnyElement>,
    /// Held open by something else (a Settings search that matched its rows), and why: the row
    /// is then not a button, has no pointer and no hover, and says why it stays open.
    pub(crate) held_open: Option<&'static str>,
}

/// One clickable fold row: the chevron, the label and its optional trailing content.
pub(crate) fn settings_fold_row<V: SettingsPage>(
    p: &SettingsPalette,
    row: FoldRow,
    on_toggle: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    cx: &mut Context<V>,
) -> AnyElement {
    let FoldRow {
        id,
        label,
        about,
        open,
        frame,
        trailing,
        held_open,
    } = row;
    let pressable = held_open.is_none();
    let ring = ui_focus_ring_inset(p.ring);
    // GPUI has no disabled state to announce, so a held-open row is plain text, not a button.
    let base = h_flex()
        .id(id.clone())
        .aria_label(label.clone())
        .aria_expanded(open)
        .accessibility_id(id)
        .w_full()
        .gap(px(10.0))
        .items_center()
        .when_some(held_open, |row, reason| row.aria_description(reason))
        .when(pressable, |row| {
            row.role(gpui::Role::Button)
                .focusable()
                .tab_stop(true)
                .focus_visible(move |this| this.shadow(ring))
                // A mouse press leaves the focus where it was.
                .on_mouse_down(gpui::MouseButton::Left, |_, window, _| {
                    window.prevent_default()
                })
                .cursor_pointer()
                .on_press(cx, move |page, window, cx| on_toggle(page, window, cx))
        });
    let framed = match frame {
        FoldFrame::Card => {
            let hover = p.raised_hover;
            base.min_h(px(ROW_MIN_HEIGHT))
                .px(px(ROW_PADDING_X))
                .rounded(px(MODAL_RADIUS_SECTION))
                .border_1()
                .border_color(hsla(p.hairline))
                .bg(hsla(p.raised))
                .when(pressable, |row| row.hover(move |this| this.bg(hsla(hover))))
        }
        FoldFrame::SectionRow | FoldFrame::ListRow => {
            let hover = p.raised_hover;
            base.min_h(px(ROW_MIN_HEIGHT))
                .px(px(ROW_PADDING_X))
                .when(pressable, |row| row.hover(move |this| this.bg(hsla(hover))))
        }
        FoldFrame::PanelHeader => {
            let hover = p.foreground_alpha(0.02);
            // The panel's border is 1px, so its inside corners are 1px tighter.
            let radius = px(MODAL_RADIUS_SECTION - 1.0);
            let header = base
                .min_h(px(PANEL_HEADER_MIN_HEIGHT))
                .px(px(PANEL_HEADER_PADDING_X))
                .rounded_t(radius)
                .when(pressable, |row| row.hover(move |this| this.bg(hsla(hover))));
            if open {
                header.border_b_1().border_color(hsla(p.hairline))
            } else {
                header.rounded_b(radius)
            }
        }
    };
    let (chevron_side, label_side) = if frame == FoldFrame::ListRow {
        // What the narrower chevron leaves on each side of the icons' column.
        let side = (LIST_ITEM_ICON - FOLD_CHEVRON) / 2.0;
        (side, ROW_GAP - 10.0)
    } else {
        (0.0, 0.0)
    };
    framed
        .child(
            settings_icon(
                if open {
                    icon::CHEVRON_DOWN
                } else {
                    icon::CHEVRON_RIGHT
                },
                FOLD_CHEVRON,
                p.muted,
            )
            .flex_shrink_0()
            .mx(px(chevron_side)),
        )
        .child(
            div()
                .min_w_0()
                .ml(px(label_side))
                .text_size(px(14.0))
                .line_height(px(18.9))
                .text_color(hsla(p.foreground))
                .child(label.clone()),
        )
        .children(about.map(|about| {
            div().ml(px(-6.0)).child(
                InfoIcon::new(p, SharedString::from(format!("{label}-about")), about).label(label),
            )
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .justify_end()
                .children(trailing),
        )
        .into_any_element()
}

/// A fold row that heads a panel (the mockups' 52px row with 20px sides).
const PANEL_HEADER_MIN_HEIGHT: f32 = 52.0;
const PANEL_HEADER_PADDING_X: f32 = 20.0;

/// Appends page `tab`'s Power User Flags fold to `blocks`: its row, and `flag_blocks` under it while
/// it is open. Nothing is added while a search runs (the matches show in place), while the page's
/// flags are hidden (`SettingsStore::power_user_flags_shown`, CDXC:Settings 2026-11-27 in
/// search.rs), or when this pass drew no flag. A deep link to a section only the fold holds opens it.
pub(crate) fn push_power_user_flags<V: SettingsPage>(
    store: &gpui::Entity<super::super::store::SettingsStore>,
    p: &SettingsPalette,
    tab: super::super::model::SettingsTabId,
    blocks: &mut Vec<super::super::page::PageBlock>,
    flag_blocks: Vec<super::super::page::PageBlock>,
    cx: &mut Context<V>,
) {
    let shown = {
        let store = store.read(cx);
        !store.is_searching() && store.power_user_flags_shown(tab)
    };
    if !shown || flag_blocks.is_empty() {
        return;
    }
    let pending = store.update(cx, |store, _| {
        store.tracker(tab).borrow().pending_scroll.clone()
    });
    if let Some(anchor) = pending
        && !blocks
            .iter()
            .any(|block| block.anchor.as_deref() == Some(&anchor))
        && flag_blocks
            .iter()
            .any(|block| block.anchor.as_deref() == Some(&anchor))
    {
        store.update(cx, |store, _| store.open_power_user_fold(tab));
    }
    let open = store.read(cx).power_user_fold_open(tab);
    blocks.push(super::super::page::PageBlock::section(
        "powerUserFlagsFold",
        power_user_flags_fold_header(
            p,
            tab,
            open,
            move |page: &mut V, _window, cx| {
                let store = page.settings_store().clone();
                store.update(cx, |store, cx| store.toggle_power_user_fold(tab, cx));
            },
            cx,
        ),
    ));
    if open {
        blocks.extend(flag_blocks);
    }
}
