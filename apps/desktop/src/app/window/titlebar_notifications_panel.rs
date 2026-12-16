//! The Notifications dropdown: the reading-panel variant behind the titlebar
//! bell. It renders the cached feed the Rust store pushed (see
//! `crate::notification_feed`), edits its own copy optimistically so clicks
//! feel instant, and sends one command per click back through the main app.
//! The rows are every online computer's (gx-core `notification_feeds.rs`): while more than one
//! computer is in the sidebar each card shows its computer's icon by the kind, and the list
//! shows one dimmed line when an offline computer has rows waiting to come back.
//!
//! CDXC:Notifications 2026-11-12 DECISION:
//! User, of the panel's header and its All / This computer / Remote bar: "need these to be smaller width", "Mark all read <- needs to be shorter pls", "i dont like this bar here, i think let's remove it and just add a icon next to the title instead of the pc (like we have in app's sidebar)". On the options page they picked the computer's own icon right after the title as in a sidebar row, in place of the name chip (Q2735 B), and this computer's rows wearing its icon too, the sidebar's rule (Q2741 B). The tabs are gone, so Mark all read and Clear all cover every row. The phone's list does the same (apps/mobile/app AttentionList.tsx). The header's actions are CDXC:Notifications 2026-11-29 on `render_notifications_header`, which supersedes the "..." menu picked here (Q2734 C).
use super::resources_style::*;
use crate::app::helpers::*;
use crate::notification_feed::{
    GpuiNotificationFeedItem, GpuiNotificationFeedState, notification_feed_relative_time,
};
use crate::*;
use ghostex_gx_core::{MachineId, NotificationFeedTab, SessionKey};

const NOTIFICATION_PANEL_BELL_ICON: &str = "titlebar/bell.svg";
const NOTIFICATION_PANEL_CHECK_ICON: &str = "titlebar/check.svg";
/// Same size as the Tips card check, floating in the card's bottom-right corner over the short footer line.
const NOTIFICATION_CARD_CHECK_SIZE: f32 = 22.0;
/// Title line height, so the line keeps one height whether or not it is hovered.
const NOTIFICATION_CARD_TITLE_LINE_HEIGHT: f32 = 18.0;
/// Clear all's icon; the phone's Notifications list uses the same (`CLEAR_ALL_GLYPH` in apps/mobile/app AttentionList.tsx).
const NOTIFICATION_PANEL_CLEAR_ICON: &str = "files-view/l-list-x-2.svg";
/// The sidebar row's computer icon size (native_sidebar/computer_mark.rs).
const NOTIFICATION_COMPUTER_ICON_SIZE: f32 = 12.0;

impl GpuiTitlebarReadingPanel {
    fn build_notification_list_rows(
        feed: &GpuiNotificationFeedState,
    ) -> Vec<super::titlebar_panels::NotificationListRow> {
        use super::titlebar_panels::NotificationListRow;
        let unread_indices: Vec<usize> = feed
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| !item.read)
            .map(|(index, _)| index)
            .collect();
        let read_indices: Vec<usize> = feed
            .items
            .iter()
            .enumerate()
            .filter(|(_, item)| item.read)
            .map(|(index, _)| index)
            .collect();
        if unread_indices.is_empty() && read_indices.is_empty() {
            return Vec::new();
        }
        let mut rows = Vec::with_capacity(feed.items.len() + 3);
        if feed.offline_notice.is_some() {
            rows.push(NotificationListRow::OfflineNotice);
        }
        let has_unread = !unread_indices.is_empty();
        if has_unread {
            rows.push(NotificationListRow::Heading {
                title: "UNREAD",
                spaced: false,
            });
            for (pos, item_index) in unread_indices.into_iter().enumerate() {
                rows.push(NotificationListRow::Item {
                    item_index,
                    spaced: pos > 0,
                });
            }
        }
        if !read_indices.is_empty() {
            rows.push(NotificationListRow::Heading {
                title: "READ",
                spaced: has_unread,
            });
            for (pos, item_index) in read_indices.into_iter().enumerate() {
                rows.push(NotificationListRow::Item {
                    item_index,
                    spaced: pos > 0,
                });
            }
        }
        rows
    }

    fn sync_notification_rows(&mut self, preserve_scroll: bool) {
        let GpuiTitlebarReadingPanelState::Notifications {
            feed,
            list_state,
            rows,
            ..
        } = &mut self.state
        else {
            return;
        };
        let old_len = rows.len();
        let next_rows = Self::build_notification_list_rows(feed);
        let new_len = next_rows.len();
        *rows = next_rows;
        if !preserve_scroll || old_len == 0 || new_len == 0 {
            list_state.reset(new_len);
        } else {
            list_state.splice(0..old_len, new_len);
        }
    }

    pub(crate) fn notifications(
        main_app: gpui::WeakEntity<GhostexGpuiApp>,
        feed: GpuiNotificationFeedState,
        _cx: &mut gpui::Context<Self>,
    ) -> Self {
        let rows = Self::build_notification_list_rows(&feed);
        let list_state = gpui::ListState::new(rows.len(), gpui::ListAlignment::Top, px(240.0));
        Self {
            main_app,
            scroll_handle: ScrollHandle::new(),
            state: GpuiTitlebarReadingPanelState::Notifications {
                feed,
                hovered_id: None,
                expanded_keys: Default::default(),
                keyboard_key: None,
                list_state,
                rows,
            },
        }
    }

    /// A fresh feed from the sidebar while the dropdown is open. The daemon's
    /// copy wins over any optimistic local edit, which is what keeps the list
    /// honest after a jump or an acknowledgement elsewhere.
    pub(super) fn update_notifications_feed(
        &mut self,
        next_feed: GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) {
        let GpuiTitlebarReadingPanelState::Notifications { feed, .. } = &mut self.state else {
            return;
        };
        if *feed == next_feed {
            return;
        }
        *feed = next_feed;
        self.sync_notification_rows(true);
        cx.notify();
    }

    fn notifications_feed_mut(&mut self) -> Option<&mut GpuiNotificationFeedState> {
        match &mut self.state {
            GpuiTitlebarReadingPanelState::Notifications { feed, .. } => Some(feed),
            _ => None,
        }
    }

    fn send_notification_feed_command(
        &self,
        action: &'static str,
        row: Option<(MachineId, String)>,
        cx: &mut gpui::Context<Self>,
    ) {
        defer_to_main_app(&self.main_app, cx, move |app, _main_window, cx| {
            app.request_notification_feed_command(
                action,
                row.as_ref().map(|(machine, id)| (machine, id.as_str())),
                NotificationFeedTab::All,
                cx,
            );
        });
    }

    /// CDXC:Notifications 2026-11-24 DECISION:
    /// Clicking a notification row opens its target without marking the row read or closing the
    /// bell popup, so the row keeps its unread highlight until the user marks it read manually or
    /// clicks away / closes the bell popup.
    fn open_notification(&mut self, key: String, cx: &mut gpui::Context<Self>) {
        let mut reveal_session_id = None;
        let mut row = None;
        if let Some(feed) = self.notifications_feed_mut()
            && let Some(index) = feed.items.iter().position(|item| item.key() == key)
        {
            let item = &feed.items[index];
            let (project_id, session_id) = item.open_target();
            // An account row has no session to reveal; the store opens the account instead.
            reveal_session_id =
                (item.account_id.is_none() && item.open_view.is_none()).then(|| {
                    match &item.machine {
                        MachineId::Local => {
                            gpui_combined_presentation_session_id(project_id, session_id)
                        }
                        MachineId::Remote(machine_id) => {
                            SessionKey::remote(machine_id, project_id, session_id)
                                .to_sidebar_session_id()
                        }
                    }
                });
            row = Some((item.machine.clone(), item.id.clone()));
        }
        let Some(row) = row else {
            return;
        };
        self.send_notification_feed_command("open", Some(row), cx);
        // The store (gx_store/notifications/) focuses and reveals the session; this only makes sure a collapsed sidebar opens so the reveal is visible, the same as the titlebar's reveal-active-session button.
        if let Some(session_id) = reveal_session_id {
            defer_to_main_app(&self.main_app, cx, move |app, _main_window, cx| {
                app.reveal_sidebar_session(&session_id, cx);
            });
        }
    }

    fn dismiss_notification(&mut self, key: String, cx: &mut gpui::Context<Self>) {
        let mut next_hovered_id = None;
        let mut row = None;
        if let Some(feed) = self.notifications_feed_mut()
            && let Some(index) = feed.items.iter().position(|item| item.key() == key)
        {
            if feed.items[index].awaiting_approval {
                return;
            }
            let removed = feed.items.remove(index);
            if !removed.read {
                feed.note_read(&removed.machine);
            }
            if feed.next_unread_id.as_deref() == Some(removed.id.as_str())
                && feed.next_unread_machine == removed.machine
            {
                feed.next_unread_id = None;
            }
            // Hover only updates on mouse movement, so the card that slides into the removed slot is marked hovered here; the pointer was on the title line, which lands inside the next card's title line.
            // Cards are grouped by read state, so the slot is filled by the next card of the same group.
            next_hovered_id = feed
                .items
                .iter()
                .skip(index)
                .find(|item| item.read == removed.read)
                .map(GpuiNotificationFeedItem::key);
            row = Some((removed.machine, removed.id));
        }
        if let GpuiTitlebarReadingPanelState::Notifications { hovered_id, .. } = &mut self.state {
            *hovered_id = next_hovered_id;
        }
        self.sync_notification_rows(true);
        if let Some(row) = row {
            self.send_notification_feed_command("dismiss", Some(row), cx);
        }
        cx.notify();
    }

    /// The row's Remove: the button goes at once, and the store removes the device on the row's
    /// computer, whose feed then comes back without it.
    fn remove_notification_device(&mut self, key: String, cx: &mut gpui::Context<Self>) {
        let mut target = None;
        if let Some(feed) = self.notifications_feed_mut()
            && let Some(item) = feed.items.iter_mut().find(|item| item.key() == key)
            && let Some(device_id) = item.remove_device.take()
        {
            target = Some((item.machine.clone(), device_id));
        }
        let Some((machine, device_id)) = target else {
            return;
        };
        self.sync_notification_rows(true);
        cx.notify();
        defer_to_main_app(&self.main_app, cx, move |app, _main_window, cx| {
            app.gx_store_remove_notification_device(machine, device_id, cx);
        });
    }

    fn toggle_notification_read(&mut self, key: String, cx: &mut gpui::Context<Self>) {
        let Some(feed) = self.notifications_feed_mut() else {
            return;
        };
        let Some(index) = feed.items.iter().position(|item| item.key() == key) else {
            return;
        };
        if feed.items[index].awaiting_approval && !feed.items[index].read {
            return;
        }
        let machine = feed.items[index].machine.clone();
        let was_read = feed.items[index].read;
        feed.items[index].read = !was_read;
        feed.items[index].seen = !was_read;
        let action = if was_read {
            feed.note_unread(&machine);
            "markUnread"
        } else {
            feed.note_read(&machine);
            "markRead"
        };
        let row = (machine, feed.items[index].id.clone());
        // The card leaves its group, so the next card of that group slides under the pointer; hand it the hover like a dismiss does.
        let next_hovered_id = feed
            .items
            .iter()
            .skip(index + 1)
            .find(|item| item.read == was_read)
            .map(GpuiNotificationFeedItem::key);
        if let GpuiTitlebarReadingPanelState::Notifications { hovered_id, .. } = &mut self.state
            && hovered_id.as_deref() == Some(key.as_str())
        {
            *hovered_id = next_hovered_id;
        }
        self.sync_notification_rows(true);
        self.send_notification_feed_command(action, Some(row), cx);
        cx.notify();
    }

    /// Reads every row, on every online computer.
    fn mark_all_notifications_read(&mut self, cx: &mut gpui::Context<Self>) {
        if let Some(feed) = self.notifications_feed_mut() {
            for item in &mut feed.items {
                if !item.awaiting_approval {
                    item.read = true;
                    item.seen = true;
                }
            }
            feed.recount_from_items();
        }
        self.sync_notification_rows(true);
        self.send_notification_feed_command("markAllRead", None, cx);
        cx.notify();
    }

    /// Clears every row, on every online computer, and closes the dropdown (CDXC:Notifications
    /// 2026-11-29 on `render_notifications_header`), the way `close_from_popup_window` does.
    fn clear_all_notifications(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) {
        if let Some(feed) = self.notifications_feed_mut() {
            feed.items.retain(|item| item.awaiting_approval);
            feed.recount_from_items();
        }
        self.sync_notification_rows(false);
        self.send_notification_feed_command("clearAll", None, cx);
        self.close_popup(window, cx);
    }

    fn set_hovered_notification(&mut self, id: &str, hovered: bool, cx: &mut gpui::Context<Self>) {
        let GpuiTitlebarReadingPanelState::Notifications { hovered_id, .. } = &mut self.state
        else {
            return;
        };
        let next = if hovered {
            Some(id.to_string())
        } else if hovered_id.as_deref() == Some(id) {
            None
        } else {
            return;
        };
        if *hovered_id != next {
            *hovered_id = next;
            cx.notify();
        }
    }

    fn render_notification_list_row(
        &self,
        row_index: usize,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        use super::titlebar_panels::NotificationListRow;
        let GpuiTitlebarReadingPanelState::Notifications {
            feed,
            hovered_id,
            rows,
            ..
        } = &self.state
        else {
            return div().into_any_element();
        };
        let Some(row) = rows.get(row_index) else {
            return div().into_any_element();
        };
        match *row {
            NotificationListRow::OfflineNotice => match feed.offline_notice.as_deref() {
                Some(notice) => div()
                    .w_full()
                    .px(px(10.0))
                    .pb(px(8.0))
                    .child(Self::render_notifications_offline_notice(notice))
                    .into_any_element(),
                None => div().into_any_element(),
            },
            NotificationListRow::Heading { title, spaced } => div()
                .w_full()
                .px(px(10.0))
                .when(spaced, |this| this.pt(px(10.0)))
                .child(Self::render_notifications_section_heading(title))
                .into_any_element(),
            NotificationListRow::Item { item_index, spaced } => match feed.items.get(item_index) {
                Some(item) => div()
                    .w_full()
                    .px(px(10.0))
                    .when(spaced, |this| this.pt(px(7.0)))
                    .child(self.render_notification_row(
                        row_index,
                        item,
                        window,
                        hovered_id.as_deref() == Some(item.key().as_str()),
                        cx,
                    ))
                    .into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    pub(super) fn render_notifications(
        &self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let GpuiTitlebarReadingPanelState::Notifications {
            feed,
            list_state,
            rows,
            ..
        } = &self.state
        else {
            unreachable!();
        };
        let is_empty = rows.is_empty();
        let offline_notice = is_empty
            .then(|| {
                feed.offline_notice
                    .as_deref()
                    .map(Self::render_notifications_offline_notice)
            })
            .flatten();
        v_flex()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(self.render_notifications_header(feed, cx))
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .min_h_0()
                    .flex_1()
                    .child(if is_empty {
                        v_flex()
                            .size_full()
                            .when_some(offline_notice, |this, notice| {
                                this.child(div().w_full().px(px(10.0)).pt(px(8.0)).child(notice))
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_h_0()
                                    .flex_1()
                                    .child(Self::render_notifications_empty_state(cx)),
                            )
                            .into_any_element()
                    } else {
                        gpui::list(
                            list_state.clone(),
                            cx.processor(|this, row_index, window, cx| {
                                this.render_notification_list_row(row_index, window, cx)
                            }),
                        )
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .pt(px(8.0))
                        .pb(px(10.0))
                        .into_any_element()
                    })
                    .when(!is_empty, |this| {
                        this.child(
                            Scrollbar::vertical(list_state)
                                .thickness(px(TITLEBAR_DROPDOWN_SCROLLBAR_WIDTH)),
                        )
                    }),
            )
            .into_any_element()
    }

    /// "<Computer> is offline. Its notifications show again when it reconnects." as a plain dimmed
    /// line at the top of the list while a remote computer's rows are waiting to come back.
    ///
    /// CDXC:Notifications 2026-11-07 DECISION: User: "don't show this all the time man". A
    /// computer that is off is normal, so this is a quiet dimmed line in the list's style, not a
    /// yellow warning banner.
    fn render_notifications_offline_notice(notice: &str) -> AnyElement {
        div()
            .w_full()
            .px(px(2.0))
            .pb(px(2.0))
            .text_size(px(11.5))
            .text_color(chrome_ink().opacity(0.50))
            .child(notice.to_string())
            .into_any_element()
    }

    /// Same heading as the Tips dropdown's UNREAD / READ groups.
    fn render_notifications_section_heading(title: &'static str) -> AnyElement {
        h_flex()
            .h(px(24.0))
            .items_center()
            .px(px(2.0))
            .pt(px(4.0))
            .pb(px(7.0))
            .text_size(px(11.0))
            .font_weight(FontWeight::BOLD)
            .text_color(chrome_ink().opacity(0.62))
            .child(title)
            .into_any_element()
    }
    /// The title, then the two actions as square icon buttons at the right end: Mark all read, then
    /// Clear all.
    /// User: do not show the notification count next to the dropdown title.
    ///
    /// CDXC:Notifications 2026-10-17 DECISION:
    /// User: "move the notification title at the top 4px to the right (add more margin from the word's left)".
    ///
    /// CDXC:Notifications 2026-11-29 DECISION:
    /// User, of the "..." menu holding Mark all read and Clear all: "pls move these 2 menu items here to be 2 icon buttons on the top right of notitifcations instead of inside dropdown so we save a click", and "also when i dismiss all please close it right away". Each is a header cell like the Resources dropdown's, with its name as a tooltip, dimmed while there is nothing to act on. Clear all is not the menu's x (the dropdown has no close button, so an x in its top right corner would read as "close" and hide that it clears everything) and, the user said of the first version, "change the clear all icon to something else pls", not a trash can (Q224); its icon is `NOTIFICATION_PANEL_CLEAR_ICON`, the same as the phone's `CLEAR_ALL_GLYPH`. Supersedes the "..." menu (Q2734 C, 2026-11-12) and its frosted menu window (2026-11-18).
    fn render_notifications_header(
        &self,
        feed: &GpuiNotificationFeedState,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let has_unread = feed
            .items
            .iter()
            .any(|item| !item.read && !item.awaiting_approval);
        let has_rows = feed.items.iter().any(|item| !item.awaiting_approval);
        let ink = chrome_ink();
        resource_header()
            .border_color(ink.opacity(0.12))
            .child(
                h_flex()
                    .min_w_0()
                    .flex_1()
                    .items_center()
                    .pl(px(8.0 + 4.0))
                    .whitespace_nowrap()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(ink.opacity(0.96))
                    .child(ghostex_i18n::tr("Notifications")),
            )
            .child(Self::render_notifications_header_button(
                "ghostex-gpui-titlebar-notifications-mark-all-read",
                "Mark all read",
                NOTIFICATION_PANEL_CHECK_ICON,
                has_unread,
                false,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.mark_all_notifications_read(cx);
                }),
            ))
            .child(Self::render_notifications_header_button(
                "ghostex-gpui-titlebar-notifications-clear-all",
                "Clear all",
                NOTIFICATION_PANEL_CLEAR_ICON,
                has_rows,
                true,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.clear_all_notifications(window, cx);
                }),
            ))
            .into_any_element()
    }

    /// One square header cell, the Resources dropdown's (`render_resource_icon_button`): a hairline
    /// on its left, the shared hover wash, and its name as a tooltip. `last` rounds the cell into
    /// the dropdown's top right corner.
    fn render_notifications_header_button(
        id: &'static str,
        label: &'static str,
        icon: &'static str,
        enabled: bool,
        last: bool,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let ink = chrome_ink();
        h_flex()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(label)
            .flex_shrink_0()
            .h_full()
            .w(px(TITLEBAR_POPUP_READING_HEADER_HEIGHT))
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(ink.opacity(0.12))
            .when(last, |this| {
                this.rounded_tr(px(RESOURCE_PANEL_RADIUS - 1.0))
            })
            .tooltip(move |window, cx| {
                gpui_component::tooltip::Tooltip::new(label).build(window, cx)
            })
            .when(enabled, |this| {
                this.cursor_pointer()
                    .hover(|this| this.bg(ink.opacity(0.14)))
                    .on_mouse_down(MouseButton::Left, listener)
            })
            .child(titlebar_svg_icon(
                icon,
                TITLEBAR_POPUP_READING_HEADER_BUTTON_ICON_SIZE,
                ink.opacity(if enabled { 0.78 } else { 0.38 }).into(),
            ))
            .into_any_element()
    }

    /// CDXC:Notifications 2026-12-13 DECISION:
    /// User (Q1582): layout A with a bounded title and description. Hovering a
    /// truncated field shows that field in full. Compare GPUI's laid-out text
    /// after wrapping and ellipsizing, so font and width changes count too.
    fn notification_field(id: String, text: String, expanded: bool, lines: usize) -> gpui::Div {
        let field = div().min_w_0().w_full().whitespace_normal();
        if expanded {
            return field.child(text);
        }
        let styled = gpui::StyledText::new(text.clone());
        let layout = styled.layout().clone();
        field.line_clamp(lines).text_ellipsis().child(
            gpui::InteractiveText::new(id, styled).tooltip(move |_, window, cx| {
                if layout.text() == text {
                    return None;
                }
                let text = text.clone();
                Some(
                    gpui_component::tooltip::Tooltip::element(move |window, _| {
                        div()
                            .min_w_0()
                            .w(px(
                                (f32::from(window.viewport_size().width) - 48.).clamp(1., 360.)
                            ))
                            .whitespace_normal()
                            .text_size(px(13.))
                            .line_height(px(18.))
                            .child(text.clone())
                    })
                    .px(px(10.))
                    .py(px(8.))
                    .build(window, cx),
                )
            }),
        )
    }

    /// This popup can be non-activating. Only take Enter or Space after Tab
    /// has selected a disclosure, never to open or acknowledge a notification.
    pub(super) fn notification_key(
        &mut self,
        key: &gpui::Keystroke,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        use super::titlebar_panels::NotificationListRow;
        let GpuiTitlebarReadingPanelState::Notifications {
            feed,
            list_state,
            rows,
            keyboard_key,
            ..
        } = &mut self.state
        else {
            return false;
        };
        let mut modifiers = key.modifiers;
        modifiers.shift = false;
        let tab = key.key == "tab" && !modifiers.modified();
        if !tab && keyboard_key.is_none() {
            return false;
        }
        let mut cards = rows
            .iter()
            .enumerate()
            .filter_map(|(row, item)| match item {
                NotificationListRow::Item { item_index, .. } => {
                    Some((row, &feed.items[*item_index]))
                }
                _ => None,
            });
        let selected = keyboard_key
            .as_ref()
            .and_then(|id| cards.clone().find(|(_, item)| item.key() == *id));
        if tab {
            let next = if key.modifiers.shift {
                cards
                    .clone()
                    .rfind(|(i, _)| selected.is_none_or(|(row, _)| *i < row))
                    .or_else(|| cards.next_back())
            } else {
                cards
                    .clone()
                    .find(|(i, _)| selected.is_none_or(|(row, _)| *i > row))
                    .or_else(|| cards.next())
            };
            if let Some((row, item)) = next {
                *keyboard_key = Some(item.key());
                list_state.scroll_to_reveal_item(row);
                cx.notify();
                return true;
            }
        } else if !key.modifiers.modified()
            && matches!(key.key.as_str(), "enter" | "space")
            && let Some((row, item)) = selected
        {
            let id = item.key();
            if list_state
                .bounds_for_item(row)
                .is_some_and(|bounds| bounds.bottom() > list_state.viewport_bounds().center().y)
            {
                list_state.scroll_to(gpui::ListOffset {
                    item_ix: row,
                    offset_in_item: px(0.),
                });
            }
            self.toggle_notification_details(row, &id, cx);
            return true;
        }
        if keyboard_key.take().is_some() {
            cx.notify();
        }
        false
    }

    fn toggle_notification_details(
        &mut self,
        row_index: usize,
        key: &str,
        cx: &mut gpui::Context<Self>,
    ) {
        let GpuiTitlebarReadingPanelState::Notifications {
            expanded_keys,
            list_state,
            ..
        } = &mut self.state
        else {
            return;
        };
        if !expanded_keys.remove(key) {
            expanded_keys.insert(key.to_owned());
        }
        list_state.remeasure_items(row_index..row_index + 1);
        cx.notify();
    }

    /// CDXC:Notifications 2026-09-11 DECISION:
    /// User: notification cards look like the Tips dropdown cards (square icon tile, bold title, muted body, check mark bottom right, UNREAD and READ groups), keeping the blue accents for ordinary unread cards. The 2026-11-02 approval decision in server/src/notification_feed/store.rs supersedes blue for an approval card, which uses the sidebar's approval red. Superseded for the blue on 2026-11-17 (Q183): the user chose that a theme's own accent (its Accent role, else a tinted preset's accent) replaces it, and the Danger role replaces the red (CDXC:Theming 2026-11-17 in notification_feed/mod.rs).
    /// User: no dismiss gutter; the X floats where the time is and, while the card is hovered, replaces the time in that same right-aligned slot.
    fn render_notification_row(
        &self,
        index: usize,
        item: &GpuiNotificationFeedItem,
        window: &Window,
        hovered: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let key = item.key();
        // GPUI keeps an open tooltip by element ID. Invalidate it on reflow
        // even when the pointer stays over the same text during a resize.
        let field_id = format!(
            "{key}-{:?}-{}",
            window.content_mask().bounds.size.width,
            window.text_system().font_generation()
        );
        let hover_id = key.clone();
        let open_id = key.clone();
        let toggle_id = key.clone();
        let read_id = key.clone();
        let remove_id = key.clone();
        let dismiss_id = key.clone();
        let time_label = notification_feed_relative_time(item.created_at_epoch_secs);
        let unread = !item.read;
        let accent = if item.awaiting_approval {
            crate::app::native_sidebar::status::APPROVAL_COLOR
        } else {
            item.kind
                .accent(CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed))
        };
        let accent_text_light = if item.awaiting_approval {
            crate::notification_feed::NOTIFICATION_URGENT_RED_TEXT_LIGHT
        } else {
            item.kind.accent_text_light()
        };
        // Broadcast mode masks what agents wrote in the bell's cards (CDXC:ScreenshotMode
        // 2026-12-16 in app/screenshot_mode.rs).
        let title = if item.title.is_empty() {
            "Session".to_string()
        } else {
            crate::app::screenshot_mode::masked_string(item.title.clone())
        };
        let expanded = matches!(&self.state,
            GpuiTitlebarReadingPanelState::Notifications { expanded_keys, .. }
                if expanded_keys.contains(&key));
        let keyboard_selected = matches!(&self.state,
            GpuiTitlebarReadingPanelState::Notifications { keyboard_key: Some(id), .. } if *id == key);
        let security = item.kind == crate::notification_feed::GpuiNotificationFeedKind::Security;
        let computer_load =
            item.kind == crate::notification_feed::GpuiNotificationFeedKind::ComputerLoad;
        let device_id = security
            && item.subtitle.len() == 32
            && item.subtitle.bytes().all(|c| c.is_ascii_hexdigit());
        let disclosure = if device_id {
            ghostex_i18n::tr("Device ID").to_string()
        } else if item.subtitle.is_empty() || (security && item.subtitle == item.kind.label()) {
            ghostex_i18n::tr(if expanded {
                "Show less"
            } else {
                "Show full text"
            })
            .to_string()
        } else {
            crate::app::screenshot_mode::masked_string(item.subtitle.clone())
        };
        // CDXC:Notifications 2026-09-11 DECISION:
        // User: one square check button per card in the bottom-right corner, shown on hover only, no X and no separate column for it.
        // On an unread card it marks the card read; on a read card it dismisses the card from history.
        let check_button: Option<AnyElement> = (hovered && !item.awaiting_approval).then(|| {
            div()
                .id(format!("ghostex-gpui-titlebar-notification-check-{index}"))
                .role(gpui::Role::Button)
                .aria_label(if unread { "Mark as read" } else { "Dismiss" })
                .absolute()
                .bottom(px(8.0))
                .right(px(8.0))
                .flex()
                .size(px(NOTIFICATION_CARD_CHECK_SIZE))
                .items_center()
                .justify_center()
                .cursor_pointer()
                .rounded(px(RESOURCE_CONTROL_RADIUS))
                .border_1()
                .border_color(if unread {
                    rgb(accent).opacity(0.45)
                } else {
                    chrome_ink().opacity(0.16)
                })
                .bg(if unread {
                    rgb(accent).opacity(0.18)
                } else {
                    chrome_ink().opacity(0.12)
                })
                .hover(move |this| {
                    this.bg(if unread {
                        rgb(accent).opacity(0.32)
                    } else {
                        chrome_ink().opacity(0.22)
                    })
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        if unread {
                            this.toggle_notification_read(read_id.clone(), cx);
                        } else {
                            this.dismiss_notification(dismiss_id.clone(), cx);
                        }
                    }),
                )
                .child(titlebar_svg_icon(
                    NOTIFICATION_PANEL_CHECK_ICON,
                    14.0,
                    chrome_ink().opacity(0.92).into(),
                ))
                .into_any_element()
        });
        let time_slot = div()
            .flex_shrink_0()
            .whitespace_nowrap()
            .text_size(px(crate::app::window::native_modal_kit::UI_TEXT_TIME - 1.0))
            .line_height(px(16.0))
            .text_color(chrome_ink().opacity(0.45))
            .child(time_label);
        // The agent's own logo when the session has one, else an icon for the kind.
        let tile_icon: AnyElement = if let Some(agent_name) = item.agent_name.as_deref()
            && let Some(icon_path) = workspace_tab_agent_icon_path(agent_name)
        {
            let mut icon_color: Hsla =
                rgb(workspace_tab_agent_icon_accent_color(agent_name)).into();
            // CDXC:Notifications 2026-09-13 WHY:
            // Agent accents target dark terminal tabs, including white logos; cap their lightness on light notification tiles while retaining the brand hue.
            // CDXC:Notifications 2026-09-15 DECISION:
            // User: Claude's notification icon uses its brand color #d97757 as-is, so it is exempt from the light-mode lightness cap.
            if CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed)
                && agent_name != "claude"
            {
                icon_color.l = icon_color.l.min(0.3);
            }
            svg()
                .path(icon_path)
                .size(px(16.0))
                .text_color(icon_color)
                .into_any_element()
        } else {
            titlebar_svg_icon(
                item.kind.icon_path(),
                16.0,
                chrome_ink().opacity(0.84).into(),
            )
            .into_any_element()
        };
        let detail = h_flex()
            .min_w_0()
            .flex_1()
            .items_start()
            .gap(px(10.0))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .size(px(28.0))
                    .items_center()
                    .justify_center()
                    .rounded(px(RESOURCE_CARD_RADIUS))
                    .bg(if unread {
                        rgb(accent).opacity(0.16)
                    } else {
                        chrome_ink().opacity(0.10)
                    })
                    .child(tile_icon),
            )
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap(px(5.0))
                    .child(
                        h_flex()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(chrome_ink().opacity(0.62))
                                    .child(item.kind.label()),
                            )
                            .when_some(item.computer_icon, |this, asset| {
                                this.child(Self::render_notification_computer_icon(asset))
                            })
                            .child(div().flex_1())
                            .child(time_slot),
                    )
                    .child(
                        Self::notification_field(
                            format!("notification-title-{field_id}"),
                            title,
                            expanded,
                            2,
                        )
                        .text_size(px(13.0))
                        .line_height(px(NOTIFICATION_CARD_TITLE_LINE_HEIGHT))
                        .font_weight(FontWeight::BOLD)
                        .text_color(chrome_ink().opacity(0.94)),
                    )
                    .when(!item.body.is_empty(), |this| {
                        this.child(
                            Self::notification_field(
                                format!("notification-body-{field_id}"),
                                crate::app::screenshot_mode::masked_string(item.body.clone()),
                                expanded,
                                2,
                            )
                            .text_size(px(12.0))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(px(17.0))
                            .text_color(chrome_ink().opacity(0.62))
                            // With no disclosure row under it, the body keeps clear of the check
                            // button in the corner.
                            .when(computer_load, |body| {
                                body.mr(px(NOTIFICATION_CARD_CHECK_SIZE + 6.0))
                            }),
                        )
                    })
                    .when(item.remove_device.is_some(), |this| {
                        this.child(Self::render_notification_remove_button(
                            index,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                window.prevent_default();
                                cx.stop_propagation();
                                this.remove_notification_device(remove_id.clone(), cx);
                            }),
                        ))
                    })
                    // A computer's low memory or disk row says everything in its title and body; a
                    // disclosure would only repeat "Ghostex".
                    .when(!computer_load, |this| {
                        this.child(
                            h_flex()
                                .id(format!("notification-details-{key}"))
                                .role(gpui::Role::Button)
                                .aria_label(disclosure.clone())
                                .aria_expanded(expanded)
                                .focusable()
                                .tab_stop(true)
                                .rounded(px(4.0))
                                .when(keyboard_selected, |button| {
                                    button.bg(chrome_ink().opacity(0.16))
                                })
                                .hover(|style| style.bg(chrome_ink().opacity(0.08)))
                                .mr(px(NOTIFICATION_CARD_CHECK_SIZE + 6.0))
                                .min_w_0()
                                .min_h(px(20.0))
                                .gap(px(4.0))
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if unread {
                                    if CHROME_LIGHT_APPEARANCE
                                        .load(std::sync::atomic::Ordering::Relaxed)
                                    {
                                        rgb(accent_text_light)
                                    } else {
                                        rgb(accent).opacity(0.85)
                                    }
                                } else {
                                    chrome_ink().opacity(0.65)
                                })
                                .child(titlebar_svg_icon(
                                    if expanded {
                                        "titlebar/chevron-down.svg"
                                    } else {
                                        "titlebar/chevron-right.svg"
                                    },
                                    12.0,
                                    chrome_ink().opacity(0.72).into(),
                                ))
                                .child(
                                    Self::notification_field(
                                        format!("notification-target-{field_id}"),
                                        disclosure,
                                        expanded,
                                        1,
                                    )
                                    .flex_1(),
                                )
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_notification_details(index, &key, cx);
                                })),
                        )
                    })
                    .when(expanded && device_id, |this| {
                        this.child(
                            div()
                                .mr(px(NOTIFICATION_CARD_CHECK_SIZE + 6.0))
                                .whitespace_normal()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(chrome_ink().opacity(0.72))
                                .child(crate::app::screenshot_mode::masked_string(
                                    item.subtitle.clone(),
                                )),
                        )
                    }),
            );
        h_flex()
            .id(format!("ghostex-gpui-titlebar-notification-row-{index}"))
            .relative()
            // The scroll column must not shrink cards to fit the panel; the column overflows and scrolls instead.
            .flex_shrink_0()
            .w_full()
            .min_h(px(72.0))
            .items_start()
            .rounded(px(RESOURCE_CARD_RADIUS))
            .border_1()
            .border_color(if unread {
                rgb(accent).opacity(0.30)
            } else {
                resource_card_border()
            })
            .bg(if unread {
                rgb(accent).opacity(0.05)
            } else if window_glass_active() {
                resource_glass_washes().panel
            } else {
                chrome_ink().opacity(0.025)
            })
            .p(px(8.0))
            .pt(px(9.0))
            .when(!unread, |this| this.opacity(0.72))
            .cursor_pointer()
            .when(hovered, |this| {
                this.opacity(1.0)
                    .bg(if unread {
                        rgb(accent).opacity(0.10)
                    } else if window_glass_active() {
                        resource_glass_washes().raised
                    } else {
                        chrome_ink().opacity(0.05)
                    })
                    .border_color(if unread {
                        rgb(accent).opacity(0.48)
                    } else {
                        chrome_ink().opacity(0.18)
                    })
            })
            .on_hover(cx.listener(move |this, hovered: &bool, _window, cx| {
                this.set_hovered_notification(&hover_id, *hovered, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.open_notification(open_id.clone(), cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.toggle_notification_read(toggle_id.clone(), cx);
                }),
            )
            .child(detail)
            .children(check_button)
            .into_any_element()
    }
    /// Remove on the row for a phone added for Easy Connect without a click: a compact neutral button
    /// (the shared neutral fills, as the app's secondary buttons), since the row is the click target.
    fn render_notification_remove_button(
        index: usize,
        on_press: impl Fn(&MouseDownEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> AnyElement {
        let fills = crate::app::window::native_modal_kit::palette::neutral_button_fills(
            CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed),
        );
        h_flex()
            .id(format!("ghostex-gpui-titlebar-notification-remove-{index}"))
            .role(gpui::Role::Button)
            .aria_label("Remove")
            .flex_shrink_0()
            .w_auto()
            .h(px(24.0))
            .px(px(10.0))
            .items_center()
            .cursor_pointer()
            .rounded(px(RESOURCE_CONTROL_RADIUS))
            .bg(crate::app::window::native_modal_kit::palette::hsla(
                fills.rest,
            ))
            .hover(move |this| {
                this.bg(crate::app::window::native_modal_kit::palette::hsla(
                    fills.hover,
                ))
            })
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .text_color(chrome_ink().opacity(0.92))
            .on_mouse_down(MouseButton::Left, on_press)
            .child(ghostex_i18n::tr("Remove"))
            .into_any_element()
    }

    /// The row's computer, as its icon right after the title: the mark a sidebar row draws for it
    /// (native_sidebar/computer_mark.rs), in the row's muted ink.
    fn render_notification_computer_icon(asset: &'static str) -> AnyElement {
        div()
            .flex_shrink_0()
            .flex()
            .items_center()
            .child(titlebar_svg_icon(
                asset,
                NOTIFICATION_COMPUTER_ICON_SIZE,
                chrome_ink().opacity(0.55).into(),
            ))
            .into_any_element()
    }

    /// The empty list: a card that names what lands here and opens the Notifications settings.
    fn render_notifications_empty_state(cx: &mut gpui::Context<Self>) -> AnyElement {
        let card = super::native_modal_kit::NoticeCard::new(
            "ghostex-gpui-titlebar-notifications-empty",
            NOTIFICATION_PANEL_BELL_ICON,
            "No notifications yet",
        )
        .body("Agents that finish or need you show up here.")
        .action(super::native_modal_kit::NoticeAction::primary(
            "Notification settings",
            super::native_modal_kit::bind_press(cx, |this: &mut Self, window, cx| {
                this.close_popup(window, cx);
                defer_to_main_app(&this.main_app, cx, |app, _main_window, cx| {
                    app.open_gpui_settings_tab("notifications", None, cx);
                });
            }),
        ))
        .render(&resource_notice_colors());
        v_flex()
            .size_full()
            .p(px(10.0))
            .items_center()
            .justify_center()
            .child(card)
            .into_any_element()
    }
}
