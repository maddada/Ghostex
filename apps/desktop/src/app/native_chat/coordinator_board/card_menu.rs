//! A card's right-click menu and its letters.

use super::*;

/// A card's ⋯ and right-click menu: the core's `menu` (Open, Mention in chat, Tags, Mark done,
/// Drop), and on a Needs you card its dock row's own actions after Open and Mention: Show in chat,
/// Mark answered, Dismiss (or Mark as read) and Snooze, which opens its choices
/// (`board_snooze_choices`). They are added here, not in the core's shared `menu`, because the
/// phone already adds them from the card's `actions` (workItemParts.tsx `workMenuRows`).
///
/// CDXC:Coordinators 2026-11-19 DECISION:
/// A Needs you card no longer opens in place (`board_dock_card`), so its menu is where these
/// actions live on the desktop, as they do in the dock row's ⋯.
pub(super) fn board_menu_entries(row: &Value) -> Vec<Value> {
    let mut entries = row["menu"].as_array().cloned().unwrap_or_default();
    let dock = &row["dock"];
    if !dock.is_object() {
        return entries;
    }
    let mut extra = Vec::new();
    // In the order the Inbox's own menu has them (gx-chat-core `extras/inbox_menu.rs`).
    if dock["markAnswered"].is_object() {
        extra.push(json!({"label": "Mark answered", "icon": "circle-check", "command": dock["markAnswered"]}));
    }
    if dock["snooze"]
        .as_array()
        .is_some_and(|choices| !choices.is_empty())
    {
        extra.push(json!({"label": "Snooze", "icon": "moon", "submenu": "snooze"}));
    }
    if dock["dismiss"].is_object() {
        let label = dock["dismissLabel"].as_str().unwrap_or("Dismiss");
        let icon = if super::work_actions::is_clear_label(label) {
            "check"
        } else {
            "x"
        };
        extra.push(json!({"label": label, "icon": icon, "command": dock["dismiss"]}));
    }
    if dock["showInChat"].is_object() {
        extra.push(
            json!({"label": "Show in chat", "icon": "message-share", "command": dock["showInChat"]}),
        );
    }
    // After Open, Copy reference and Reference in chat, before Tags, Mark done and Drop.
    let at = entries
        .iter()
        .position(|entry| {
            !matches!(
                entry["command"]["type"].as_str(),
                Some("insertBoardReference" | "copyText")
            ) && text(entry, "label") != text(row, "openLabel")
        })
        .unwrap_or(entries.len());
    entries.splice(at..at, extra);
    entries
}

/// A card's Snooze choices: its opened card's (`actions.snooze`), else its dock row's (a Needs you
/// card's menu, gx-chat-core `card_menu`).
fn board_snooze_choices(row: &Value) -> Vec<Value> {
    row["actions"]["snooze"]
        .as_array()
        .filter(|choices| !choices.is_empty())
        .or_else(|| row["dock"]["snooze"].as_array())
        .cloned()
        .unwrap_or_default()
}

/// An open card menu: its card, the window point it opened at, whether it shows its Tags, or only
/// the card's Snooze lengths (its Snooze button), and the window its board is in (the docked
/// chat's, or the floating board's or the columns' own) with that window's size.
pub(crate) struct BoardCardMenu {
    pub(super) key: String,
    pub(super) at: gpui::Point<gpui::Pixels>,
    pub(super) tags: bool,
    snooze: bool,
    /// Custom…'s picker, in place of the Snooze lengths.
    picker: Option<gpui::Entity<crate::app::window::snooze_picker::SnoozePicker>>,
    parent: gpui::AnyWindowHandle,
    viewport: gpui::Size<gpui::Pixels>,
}

/// The card button a menu belongs to (window/menu_press.rs): its Snooze, or its ⋯.
fn card_button(key: &str, snooze: bool) -> String {
    format!("board-card:{snooze}:{key}")
}

impl BoardCardMenu {
    fn button(&self) -> String {
        card_button(&self.key, self.snooze)
    }

    /// Its width, unscaled.
    pub(super) fn width(&self) -> f32 {
        if self.picker.is_some() {
            // The picker inside the panel's inset and hairline.
            crate::app::window::snooze_picker::SNOOZE_PICKER_WIDTH + 2.0 * BOARD_MENU_PADDING + 2.0
        } else if self.snooze {
            BOARD_SNOOZE_MENU_WIDTH
        } else {
            BOARD_MENU_WIDTH
        }
    }
}

/// The card menu's width and inset (unscaled); its rows are the sidebar menu's.
const BOARD_MENU_WIDTH: f32 = 220.0;
const BOARD_MENU_PADDING: f32 = 6.0;
/// The Snooze lengths' width (unscaled): their words are short.
const BOARD_SNOOZE_MENU_WIDTH: f32 = 160.0;

impl NativeChatView {
    /// A click on a card's ⋯: opens its menu at `at`, or closes it when it is the one open.
    pub(super) fn toggle_board_card_menu(
        &mut self,
        key: &str,
        at: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let open = self
            .board
            .menu
            .as_ref()
            .is_some_and(|menu| menu.key == key && !menu.snooze);
        if open {
            self.close_board_card_menu(cx);
        } else if !crate::app::window::menu_press::closed_by_this_press(&card_button(key, false)) {
            self.open_board_card_menu(key, at, window, cx);
        }
    }

    /// Opens a card's menu at `at` (window coordinates of `window`, the window its board is in),
    /// on its first page.
    pub(super) fn open_board_card_menu(
        &mut self,
        key: &str,
        at: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.board.menu = Some(BoardCardMenu {
            key: key.to_string(),
            at,
            tags: false,
            snooze: false,
            picker: None,
            parent: window.window_handle(),
            viewport: window.viewport_size(),
        });
        self.sync_board_card_menu_host(cx);
        cx.notify();
    }

    /// Opens the card's menu as its Snooze lengths alone (the card's Snooze button) at `at`, or
    /// closes it when that is what is open: the card menu's surface, so under window glass it is
    /// the same frosted window, and its frame opens upward where it would pass the window's bottom.
    ///
    /// CDXC:Coordinators 2026-11-10 DECISION:
    /// The user runs the app with window transparency and dislikes dark opaque fills on glass; the
    /// Work panel's Snooze lengths were a small menu of their own in the opaque sidebar menu
    /// colours, cut by the floating Work card's bottom edge. They are now a page of the card's
    /// right-click menu, which already takes the frosted window under glass and flips up.
    pub(in crate::app::native_chat) fn toggle_board_card_snooze(
        &mut self,
        key: &str,
        at: gpui::Point<gpui::Pixels>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .board
            .menu
            .as_ref()
            .is_some_and(|menu| menu.key == key && menu.snooze)
        {
            self.close_board_card_menu(cx);
            return;
        }
        if crate::app::window::menu_press::closed_by_this_press(&card_button(key, true)) {
            return;
        }
        self.board.menu = Some(BoardCardMenu {
            key: key.to_string(),
            at,
            tags: false,
            snooze: true,
            picker: None,
            parent: window.window_handle(),
            viewport: window.viewport_size(),
        });
        self.sync_board_card_menu_host(cx);
        cx.notify();
    }

    /// Custom… in the card's Snooze lengths: its picker takes their place, so the floating Work
    /// card stays open (window/snooze_picker.rs).
    fn open_board_card_snooze_picker(
        &mut self,
        command: Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let previous = window.focused(cx);
        let view = cx.weak_entity();
        let answer = std::rc::Rc::new(
            move |end: Option<i64>, window: &mut Window, cx: &mut gpui::App| {
                if let Some(previous) = &previous {
                    previous.focus(window, cx);
                }
                let _ = view.update(cx, |this, cx| match end {
                    Some(end) => {
                        this.close_board_card_menu(cx);
                        this.invoke(
                            ghostex_gx_protocol::snooze::with_custom_end(&command, end),
                            cx,
                        );
                    }
                    None => {
                        if let Some(menu) = this.board.menu.as_mut() {
                            menu.picker = None;
                        }
                        this.sync_board_card_menu_host(cx);
                        cx.notify();
                    }
                });
            },
        );
        let appearance = ChatAppearance::current(&self.snapshot);
        let picker = super::option_menu::snooze_picker(&appearance, answer, window, cx);
        if let Some(menu) = self.board.menu.as_mut() {
            menu.picker = Some(picker);
        }
        self.sync_board_card_menu_host(cx);
        cx.notify();
    }

    /// Closes the card's menu and its frosted window.
    pub(in crate::app::native_chat) fn close_board_card_menu(&mut self, cx: &mut Context<Self>) {
        if self.board.menu.take().is_some() {
            crate::app::window::frosted_host::hide_frosted_host(
                crate::app::window::frosted_host::FrostedHostKind::BoardCardMenu,
                cx,
            );
            cx.notify();
        }
    }

    /// Shows the card's menu on its Tags page, or back on its first page.
    fn show_board_card_menu_tags(&mut self, tags: bool, cx: &mut Context<Self>) {
        if let Some(menu) = self.board.menu.as_mut() {
            menu.tags = tags;
        }
        self.sync_board_card_menu_host(cx);
        cx.notify();
    }

    /// The open card's row, wherever its board lists it.
    pub(super) fn board_menu_row(&self, key: &str) -> Option<Value> {
        let board = self.board_value()?;
        board["groups"]
            .as_array()?
            .iter()
            .flat_map(|group| {
                group["rows"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(group["columnRows"].as_array().into_iter().flatten())
            })
            .find(|row| text(row, "key") == key)
            .cloned()
    }

    /// The menu's frame in its window: its rows' height at the sidebar menu's metrics, opening at
    /// the click and kept inside the window.
    fn board_card_menu_frame(&self, menu: &BoardCardMenu) -> Option<gpui::Bounds<gpui::Pixels>> {
        let row = self.board_menu_row(&menu.key)?;
        let s = ChatAppearance::current(&self.snapshot).scale;
        let rows = if menu.picker.is_some() {
            crate::app::window::snooze_picker::SNOOZE_PICKER_HEIGHT
        } else if menu.snooze {
            board_snooze_choices(&row)
                .iter()
                .map(|choice| {
                    if choice["separator"] == true {
                        SIDEBAR_MENU_SEPARATOR_HEIGHT
                    } else {
                        SIDEBAR_MENU_ROW_HEIGHT
                    }
                })
                .sum()
        } else if menu.tags {
            let options = self
                .board_value()
                .and_then(|board| board["tagOptions"].as_array().map(Vec::len))
                .unwrap_or(0);
            let untag = usize::from(!text(&row, "tag").is_empty());
            (1 + untag + options) as f32 * SIDEBAR_MENU_ROW_HEIGHT + SIDEBAR_MENU_SEPARATOR_HEIGHT
        } else {
            board_menu_entries(&row).len() as f32 * SIDEBAR_MENU_ROW_HEIGHT
        };
        let width = menu.width();
        let size = gpui::size(
            px(width * s),
            px((rows + 2.0 * BOARD_MENU_PADDING) * s + 2.0),
        );
        let margin = px(8.0);
        let x = menu
            .at
            .x
            .min(menu.viewport.width - size.width - margin)
            .max(margin);
        let y = if menu.at.y + size.height + margin > menu.viewport.height {
            (menu.at.y - size.height).max(margin)
        } else {
            menu.at.y
        };
        Some(gpui::Bounds::new(gpui::point(x, y), size))
    }

    /// Under window glass the menu draws in a frosted window of its own over its board's window,
    /// as the sidebar's menu does; otherwise in place (`board_card_menu`).
    fn sync_board_card_menu_host(&mut self, cx: &mut Context<Self>) {
        use crate::app::window::frosted_host::{
            FrostedHostKind, frosted_hosting_active, hide_frosted_host, show_frosted_host,
        };
        let frame = self.board.menu.as_ref().and_then(|menu| {
            Some((
                menu.parent,
                menu.key.clone(),
                self.board_card_menu_frame(menu)?,
            ))
        });
        match frame {
            Some((parent, key, frame)) if frosted_hosting_active() => {
                let view = cx.entity();
                show_frosted_host(
                    FrostedHostKind::BoardCardMenu,
                    parent,
                    frame,
                    None,
                    std::rc::Rc::new(move |_, cx| {
                        view.read(cx)
                            .board_card_menu_panel(&key, true, view.clone(), cx)
                            .unwrap_or_else(|| div().into_any_element())
                    }),
                    None,
                    cx,
                );
            }
            _ => hide_frosted_host(FrostedHostKind::BoardCardMenu, cx),
        }
    }

    /// The card's menu where its card is drawn, while it is open: the panel itself, or under
    /// window glass an invisible stand-in that holds its place and closes it on a click outside
    /// (the frosted window draws it, `sync_board_card_menu_host`).
    pub(super) fn board_card_menu(
        &self,
        row: &Value,
        _p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self
            .board
            .menu
            .as_ref()
            .filter(|menu| menu.key == text(row, "key"))?;
        let frame = self.board_card_menu_frame(menu)?;
        let hosted = crate::app::window::frosted_host::frosted_hosting_active();
        let content = if hosted {
            div()
                .w(frame.size.width)
                .h(frame.size.height)
                .occlude()
                .into_any_element()
        } else {
            self.board_card_menu_panel(&menu.key, false, cx.entity(), cx)?
        };
        Some(
            gpui::deferred(
                gpui::anchored().position(frame.origin).child(
                    div()
                        .id("chat-board-card-menu-place")
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            if let Some(menu) = &this.board.menu {
                                crate::app::window::menu_press::note_menu_closed(menu.button());
                            }
                            this.close_board_card_menu(cx);
                        }))
                        // The Custom… picker is typed in.
                        .when(menu.picker.is_none(), |place| {
                            let view = cx.weak_entity();
                            place.child(menu_letter_reader(
                                "chat-board-card-menu-letters",
                                move |letter, window, cx| {
                                    let _ = view.update(cx, |this, cx| {
                                        this.pick_board_menu_letter(letter, window, cx);
                                    });
                                },
                            ))
                        })
                        .child(content),
                ),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }

    /// The card menu's panel, built as the sessions sidebar's right-click menu is
    /// (`native_sidebar/menus.rs`): its surface, outline, ink and hover from the shared popup
    /// menu colours, its 34px rows, 6px inset, 8px corners and 16px icons; frosted (`frosted`) it
    /// takes the frosted menus' surface over its window's blur.
    ///
    /// CDXC:Coordinators 2026-11-06 DECISION:
    /// User, of the board card's right-click / ⋯ menu drawn in the chat's opaque menu tone ("Open
    /// link, Mention in chat, Tags, Mark done, Remove from board" on near-black): "pls make this
    /// context menu look like the one we have in the sessions sidebar. it's so dark now". The card
    /// menu and its Tags page take the sidebar menu's surface, rows, icons, hover and spacing, in the
    /// docked board, the floating board and the columns; under window glass it is a frosted window
    /// of its own (`FrostedHostKind::BoardCardMenu`), as the sidebar's menu is, never a black slab
    /// on the glass. Supersedes the card menu in `menu_opaque`.
    fn board_card_menu_panel(
        &self,
        key: &str,
        frosted: bool,
        view: gpui::Entity<Self>,
        _cx: &gpui::App,
    ) -> Option<AnyElement> {
        use crate::app::helpers::{
            chrome_uses_light_appearance, popup_menu_surface, titlebar_popup_menu_background,
            titlebar_popup_menu_border_color, titlebar_popup_menu_foreground,
            titlebar_popup_menu_hover_color,
        };
        let menu = self.board.menu.as_ref().filter(|menu| menu.key == key)?;
        let row = self.board_menu_row(key)?;
        let s = ChatAppearance::current(&self.snapshot).scale;
        let foreground = titlebar_popup_menu_foreground();
        let hover = titlebar_popup_menu_hover_color();
        let light = chrome_uses_light_appearance();
        // A tag's colour as the sidebar's menu draws it: on a light menu a step darker (the
        // favourite's star stays gold).
        let tint = |hex: &str, icon: &str| -> gpui::Hsla {
            let Some(color) = u32::from_str_radix(hex.trim_start_matches('#'), 16).ok() else {
                return foreground;
            };
            let color = if !light {
                color
            } else if icon == "star-filled" {
                0xf6c944
            } else {
                let channel = |shift: u32| ((color >> shift & 255) as f32 * 0.42).round() as u32;
                channel(16) << 16 | channel(8) << 8 | channel(0)
            };
            rgb(color).into()
        };
        let item = |id: String,
                    label: String,
                    letter: Option<MenuLetter>,
                    icon: Option<(String, gpui::Hsla)>,
                    checked: bool| {
            div()
                .id(gpui::SharedString::from(id))
                .role(gpui::Role::MenuItem)
                .aria_label(label.clone())
                .w_full()
                .h(px(SIDEBAR_MENU_ROW_HEIGHT * s))
                .flex_shrink_0()
                .flex()
                .items_center()
                .px(px(10.0 * s))
                .gap(px(8.0 * s))
                .rounded(px(6.0 * s))
                .cursor_pointer()
                .hover(move |style| style.bg(hover))
                .when_some(icon, |row, (path, color)| {
                    row.child(
                        svg()
                            .path(path)
                            .size(px(16.0 * s))
                            .flex_shrink_0()
                            .text_color(color),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(label),
                )
                .when(checked, |row| {
                    row.child(
                        svg()
                            .path("titlebar/check.svg")
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .text_color(foreground),
                    )
                })
                .children(
                    menu_row_key(letter, None).map(|key| menu_key_cell(key, foreground.into(), s)),
                )
        };
        let separator = || {
            div()
                .h(px(SIDEBAR_MENU_SEPARATOR_HEIGHT * s))
                .flex_shrink_0()
                .flex()
                .items_center()
                .child(
                    div()
                        .h(px(1.0))
                        .w_full()
                        .bg(titlebar_popup_menu_border_color()),
                )
        };
        let mut panel = div()
            .id("chat-board-card-menu")
            .role(gpui::Role::Menu)
            .aria_label("Card actions")
            .font_family(crate::ui_fonts::UI_FONT)
            .when(frosted, |panel| panel.size_full())
            .when(!frosted, |panel| panel.w(px(menu.width() * s)))
            .flex()
            .flex_col()
            .p(px(BOARD_MENU_PADDING * s))
            .rounded(px(8.0 * s))
            .border_1()
            .border_color(titlebar_popup_menu_border_color())
            .map(|panel| {
                // Inside the window over an art theme the menu shows the blurred artwork under its
                // colour (helpers/floating_glass.rs).
                let backdrop = (!frosted)
                    .then(|| {
                        crate::app::helpers::floating_glass_backdrop(
                            gpui::Corners::all(px(8.0 * s)),
                            titlebar_popup_menu_background(),
                            light,
                        )
                    })
                    .flatten();
                panel
                    .relative()
                    .bg(if frosted {
                        popup_menu_surface()
                    } else if backdrop.is_some() {
                        gpui::transparent_black()
                    } else {
                        titlebar_popup_menu_background()
                    })
                    .children(backdrop)
            })
            .text_color(foreground)
            .font_weight(gpui::FontWeight::NORMAL)
            .text_size(px(13.0 * s))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if menu.picker.is_some() {
            panel = panel.children(menu.picker.clone());
        } else if menu.snooze {
            let choices = board_snooze_choices(&row);
            let letters = MenuRowLetters::new(&choices, str::to_owned);
            for (index, choice) in choices.into_iter().enumerate() {
                if choice["separator"] == true {
                    panel = panel.child(separator());
                    continue;
                }
                let view = view.clone();
                panel = panel.child(
                    item(
                        format!("chat-board-card-snooze:{index}"),
                        text(&choice, "label"),
                        letters.letter(index, None),
                        None,
                        false,
                    )
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        view.update(cx, |this, cx| {
                            this.pick_board_snooze_choice(&choice, window, cx);
                        });
                    }),
                );
            }
        } else if menu.tags {
            let back = view.clone();
            panel = panel.child(
                item(
                    "chat-board-card-menu-back".to_string(),
                    "Tag As".to_string(),
                    None,
                    Some(("titlebar/chevron-left.svg".to_string(), foreground)),
                    false,
                )
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    back.update(cx, |this, cx| this.show_board_card_menu_tags(false, cx));
                }),
            );
            panel = panel.child(separator());
            let current = text(&row, "tag");
            let set_tag = row["setTag"].clone();
            let pick = |command: Value| {
                let view = view.clone();
                move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut gpui::App| {
                    cx.stop_propagation();
                    let command = command.clone();
                    view.update(cx, |this, cx| {
                        this.close_board_card_menu(cx);
                        this.invoke(command, cx);
                    });
                }
            };
            if !current.is_empty() {
                let mut clear = set_tag.clone();
                clear["tag"] = json!("");
                panel = panel.child(
                    item(
                        "chat-board-card-menu-untag".to_string(),
                        "No tag".to_string(),
                        None,
                        Some(("titlebar/tag-off.svg".to_string(), foreground)),
                        false,
                    )
                    .on_click(pick(clear)),
                );
            }
            let options = self
                .board_value()
                .and_then(|board| board["tagOptions"].as_array().cloned())
                .unwrap_or_default();
            for option in options {
                let value = text(&option, "value");
                let icon = text(&option, "icon");
                let mut command = set_tag.clone();
                command["tag"] = json!(value);
                panel = panel.child(
                    item(
                        format!("chat-board-card-menu-tag:{value}"),
                        text(&option, "label"),
                        None,
                        Some((
                            format!("titlebar/{icon}.svg"),
                            tint(&text(&option, "color"), &icon),
                        )),
                        value == current,
                    )
                    .on_click(pick(command)),
                );
            }
        } else {
            let agent_icon = text(&row, "agentIcon");
            let entries = board_menu_entries(&row);
            let letters = MenuRowLetters::new(&entries, str::to_owned);
            let opens_page =
                |entry: &Value| matches!(text(entry, "submenu").as_str(), "tags" | "snooze");
            let arrows = entries.iter().any(opens_page);
            for (index, entry) in entries.into_iter().enumerate() {
                let label = text(&entry, "label");
                let icon = match text(&entry, "icon").as_str() {
                    "agent" => format!("agent-icons/{agent_icon}.svg"),
                    "moon" => "modals/settings/moon.svg".to_string(),
                    icon => format!("titlebar/{icon}.svg"),
                };
                let mut row_element = item(
                    format!("chat-board-card-menu:{label}"),
                    label,
                    letters.letter(index, None),
                    Some((icon, foreground)),
                    false,
                );
                if opens_page(&entry) {
                    row_element = row_element.child(
                        svg()
                            .path("titlebar/chevron-right.svg")
                            .size(px(14.0 * s))
                            .flex_shrink_0()
                            .text_color(foreground),
                    );
                } else if arrows {
                    // The arrow's column, so the letters line up.
                    row_element = row_element.child(div().w(px(14.0 * s)).flex_shrink_0());
                }
                let view = view.clone();
                panel = panel.child(row_element.on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    view.update(cx, |this, cx| this.pick_board_menu_entry(&entry, cx));
                }));
            }
        }
        Some(panel.into_any_element())
    }

    /// A press on a row of the card menu's first page: Tag As and a Needs you card's Snooze open
    /// their page (`board_snooze_choices`), the rest closes the menu and runs.
    fn pick_board_menu_entry(&mut self, entry: &Value, cx: &mut Context<Self>) {
        match text(entry, "submenu").as_str() {
            "tags" => {
                self.show_board_card_menu_tags(true, cx);
                return;
            }
            "snooze" => {
                if let Some(menu) = self.board.menu.as_mut() {
                    menu.snooze = true;
                }
                self.sync_board_card_menu_host(cx);
                cx.notify();
                return;
            }
            _ => {}
        }
        let command = &entry["command"];
        self.close_board_card_menu(cx);
        if command["type"] == "insertBoardReference" {
            self.insert_board_reference(&text(command, "reference"), cx);
        } else if command["type"] == "copyText" {
            // Copy reference (gx-chat-core `card_menu`).
            crate::app::helpers::gpui_copy_to_clipboard(
                gpui::ClipboardItem::new_string(text(command, "text").to_string()),
                cx,
            );
        } else {
            self.invoke_board_jump(command.clone(), cx);
            if command["type"] == "openMarkdownLink" {
                self.close_pill_menu(cx);
            }
        }
    }

    /// A press on one of the card menu's Snooze lengths; Custom… shows its picker.
    fn pick_board_snooze_choice(
        &mut self,
        choice: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let command = choice["command"].clone();
        if choice["custom"] == true {
            self.open_board_card_snooze_picker(command, window, cx);
            return;
        }
        self.close_board_card_menu(cx);
        self.invoke(command, cx);
    }

    /// An action's letter pressed while the card's menu is up. The tags page has none: its rows
    /// are the user's own tags.
    fn pick_board_menu_letter(
        &mut self,
        letter: char,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((key, snooze)) = self
            .board
            .menu
            .as_ref()
            .filter(|menu| !menu.tags || menu.snooze)
            .map(|menu| (menu.key.clone(), menu.snooze))
        else {
            return;
        };
        let Some(row) = self.board_menu_row(&key) else {
            return;
        };
        let rows = if snooze {
            board_snooze_choices(&row)
        } else {
            board_menu_entries(&row)
        };
        let Some((index, _)) = MenuRowLetters::new(&rows, str::to_owned).picks(letter) else {
            return;
        };
        if snooze {
            self.pick_board_snooze_choice(&rows[index], window, cx);
        } else {
            self.pick_board_menu_entry(&rows[index], cx);
        }
    }
}
