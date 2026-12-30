//! What a row is made of: its menu, pills, question and age.

use super::super::page_card::{PAGE_CARD_HOST_COMMAND, exported_page_url};
use super::*;
use ghostex_gx_chat_core::extras::page_menu::PageAction;

/// The menu command that shows or hides a card's text for agents (dock_row_card.rs
/// `toggle_for_agents`, from `invoke`).
pub(in crate::app::native_chat) const FOR_AGENTS: &str = "showForAgents";

/// What each action of a row's menu (gx-chat-core `extras/inbox_menu.rs`) looks like and runs here:
/// its icon, the words of its hover card, and the menu row's command. `None` when the row has
/// nothing for it.
fn menu_action(action: &str, label: &str, row: &Value) -> Option<Value> {
    // Reply and Ask for changes both open the floating reply box (reply_popover.rs).
    let write = |question: &Value| json!({ "type": "replyToSelection", "question": question });
    let copy = |words: &str| json!({ "type": "copyText", "text": words });
    let (icon, tooltip, command) = match action {
        "approve" => (
            "titlebar/check.svg",
            "Tell the agent to go ahead with this, such as merging it. You have a few seconds to undo.",
            row["review"]["approve"]["command"].clone(),
        ),
        "reply" => (
            "titlebar/arrow-back-up.svg",
            "Write to the agent about this in your own words.",
            write(&row["reply"]),
        ),
        // Under Recent (gx-chat-core extras/recent_menu.rs): the label says who gets it.
        "replyTo" => (
            "titlebar/arrow-back-up.svg",
            "Write to whoever sent this. They get its title and your answer with your words.",
            write(&row["replyTo"]),
        ),
        "changeAnswer" => {
            return Some(json!({
                "label": label,
                "iconPath": "titlebar/edit.svg",
                "tooltip": "Pick another answer. The agent is told what you changed.",
                "children": row["changeAnswer"],
            }));
        }
        "rate" => {
            return Some(json!({
                "label": label,
                "iconPath": "titlebar/arrows-sort.svg",
                "tooltip": ghostex_gx_protocol::suggestion_ratings::MENU_HINT,
                "children": row["rate"],
            }));
        }
        "openThread" => {
            let agent = text(&row["sender"], "agent");
            let mut item = json!({
                "label": label,
                "tooltip": "Open the chat that sent this, where it was sent. Its agent isn't started.",
                "command": row["openThread"],
            });
            match crate::app::helpers::workspace_tab_agent_icon_path(&agent) {
                Some(_) => item["icon"] = json!(agent),
                None => item["iconPath"] = json!("titlebar/message-circle.svg"),
            }
            return Some(item);
        }
        "copyText" => (
            "titlebar/copy.svg",
            "Copy the question and your answer as text.",
            copy(&text(row, "copyText")),
        ),
        "askForChanges" => (
            "titlebar/edit.svg",
            "Tell the agent what to change on this page. It makes a new version for you.",
            write(&row["askForChanges"]),
        ),
        "markAnswered" => (
            "titlebar/circle-check.svg",
            "Close this question because you already answered it in the chat in your own words. The agent gets a short message saying so.",
            row["markAnswered"].clone(),
        ),
        "unsnooze" => (
            "titlebar/alarm-off.svg",
            "Bring this back to the list now instead of waiting for the snooze to end.",
            row["unsnooze"].clone(),
        ),
        "snooze" => {
            return Some(json!({
                "label": label,
                "iconPath": "modals/settings/moon.svg",
                "tooltip": "Hide this from the list and the counts until the time you pick, then it comes back by itself, even after a restart. Indefinite keeps it in Snoozed until you bring it back.",
                "children": super::option_menu::snooze_rows(&row["snooze"], None),
            }));
        }
        "askLater" => {
            return Some(json!({
                "label": label,
                "iconPath": "modals/settings/moon.svg",
                "tooltip": "Put this back in your Inbox at the time you pick. Until then it waits under Snoozed.",
                "children": super::option_menu::snooze_rows(&row["askLater"], None),
            }));
        }
        "seen" | "dismiss" => (
            if super::work_actions::is_clear_label(label) {
                "titlebar/check.svg"
            } else {
                "titlebar/x.svg"
            },
            dismiss_tooltip(label, row, &row[action]),
            row[action].clone(),
        ),
        "dismissWhy" => (
            "titlebar/x.svg",
            "Dismiss this and write why. The next agent that comes across the same thing reads it.",
            write(&row["dismissWhy"]),
        ),
        "copyCommand" => (
            "titlebar/copy.svg",
            "Copy the command this to-do asks you to run, ready to paste in a terminal.",
            copy(command_to_copy(row).trim()),
        ),
        "showInChat" => (
            "titlebar/message-share.svg",
            "Scroll the chat to the reply where the agent asked this.",
            row["showInChat"].clone(),
        ),
        // Back where it came from, unread (gx-chat-core extras/recent_answers.rs, where the user's
        // decision lives).
        "markUnread" => (
            "titlebar/circle-dot.svg",
            "Put this back in the list where it came from, unread again, on every device.",
            row["markUnread"].clone(),
        ),
        // The row's question, page or work item as a link named by its words, which keeps the
        // chat's session, for pasting into another chat (gx-chat-core `item_references.rs`).
        "copyReference" => (
            "titlebar/hash.svg",
            "Copy a link to this item, named by its title, to paste into any chat, including another agent's.",
            copy(
                &Some(text(row, "reference"))
                    .filter(|reference| !reference.is_empty())
                    .unwrap_or_else(|| text(row, "mention")),
            ),
        ),
        // Shows or hides the item's links and numbers on its card (dock_row_card.rs).
        "forAgents" => (
            "titlebar/robot.svg",
            "Show the links and numbers agents use, such as pull requests and work numbers.",
            json!({ "type": FOR_AGENTS, "key": row["key"] }),
        ),
        _ => return None,
    };
    Some(json!({
        "label": label,
        "iconPath": icon,
        "tooltip": tooltip,
        "command": command,
    }))
}

/// A row of the page's own menu (gx-chat-core `extras/page_menu.rs`) as the menu draws it, or
/// `Some(None)` for one this client can't do. `None` when `entry` is one of the row's others.
#[allow(clippy::option_option)]
fn page_action(entry: &Value, page: &Value) -> Option<Option<Value>> {
    let action = PageAction::named(&text(entry, "action"), page)?;
    if !crate::app::native_inbox::on_this_client(action) {
        return Some(None);
    }
    let mut item = json!({
        "label": action.label(),
        "iconPath": action.icon(),
        "tooltip": action.hint(),
    });
    if let Some(rows) = entry["rows"].as_array() {
        let rows: Vec<Value> = (rows.iter())
            .filter_map(|row| page_action(row, page).flatten())
            .collect();
        item["children"] = json!(rows);
        return Some(Some(item));
    }
    let url = text(page, "url");
    let host = |event: Value| json!({ "type": PAGE_CARD_HOST_COMMAND, "event": event });
    item["command"] = match action {
        PageAction::TakeBack | PageAction::PutBack => page["answer"].clone(),
        PageAction::Star | PageAction::Unstar => page["star"].clone(),
        PageAction::CopyReference => json!({ "type": "copyText", "text": page["reference"] }),
        PageAction::ShareLink => host(json!({
            "type": "shareVisualPage",
            "pageId": page["id"],
            "title": page["title"],
        })),
        PageAction::Import => host(json!({ "type": "importPageAnswers" })),
        PageAction::OpenInBrowser if cfg!(ghostex_web) => {
            json!({ "type": "openMarkdownLink", "href": url, "external": true })
        }
        PageAction::OpenInBrowser => host(json!({
            "type": "openVisualPageInOtherBrowser",
            "url": url,
            "external": true,
        })),
        PageAction::Export if cfg!(ghostex_web) => {
            json!({ "type": "openMarkdownLink", "href": exported_page_url(&url), "external": true })
        }
        PageAction::Export => host(json!({ "type": "exportVisualPage", "url": url })),
        PageAction::SendToClaude => host(json!({ "type": "sendVisualPageToClaude", "url": url })),
        _ => return Some(None),
    };
    Some(Some(item))
}

/// The hover text of a row's Dismiss or Seen, by what its command really does: neither messages the
/// agent now (server/src/session_chat_dismissed.rs tells it with its next message), and Recent's
/// Mark as unread brings each back. An approval's notice only closes the card.
fn dismiss_tooltip(label: &str, row: &Value, command: &Value) -> &'static str {
    if command["type"] == "dismissNotice" {
        return "Close this notice. Nothing is sent to the agent.";
    }
    match label {
        "Seen" => {
            "Mark this as seen and take it off the list. The agent hears of it with the next message it gets. Find it under Recent to mark it unread again."
        }
        "All seen" => {
            "Mark every page in this group as read and take them off the list. The agent hears of it with the next message it gets."
        }
        _ if row["review"].is_object() => {
            "Take this off the list without checking it. Nothing is approved. Find it under Recent to bring it back."
        }
        _ if row["noteKind"] == "suggestion" => {
            "Take this suggestion off the list. Agents won't send it again. Find it under Recent to bring it back."
        }
        _ if command["type"] == "markAllInboxRead" => {
            "Take this to-do off the list without doing it. The agent hears of it with the next message it gets. Find it under Recent to bring it back."
        }
        _ => {
            "Close this without answering it. The agent isn't messaged now; it hears of it with the next message it gets. Find it under Recent to bring it back."
        }
    }
}

impl NativeChatView {
    /// A row's ⋯ and right-click menu, in every section of the Inbox and on the opened card: the
    /// rows and headings gx-chat-core put on it (`extras/inbox_menu.rs`, which holds the user's
    /// decision), as the app's dropdown rows (`{label, command}`, a submenu's under `children`).
    pub(in crate::app::native_chat) fn row_menu(row: &Value) -> Vec<Value> {
        row["menu"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|entry| {
                if entry["heading"] == true || entry["separator"] == true {
                    return Some(entry.clone());
                }
                if row["pageMenu"].is_object()
                    && let Some(action) = page_action(entry, &row["pageMenu"])
                {
                    return action;
                }
                let mut item = menu_action(&text(entry, "action"), &text(entry, "label"), row)?;
                if entry["letter"].is_string() {
                    item["letter"] = entry["letter"].clone();
                }
                Some(item)
            })
            .collect()
    }

    /// An opened row's item pills (gx-chat-core `item_pills`): a dot in the item's state colour
    /// (an item that waits on the answer in the blocked red) and its short id, its whole name and
    /// state in the tooltip, a click opening it in the Work panel. `PillFit::Dots` drops the ids,
    /// `PillFit::Plus` draws one "+N" pill whose click lists them.
    pub(in crate::app::native_chat) fn item_pill_elements(
        &self,
        key: &str,
        pills: &[Value],
        fit: PillFit,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        if pills.is_empty() {
            return Vec::new();
        }
        let shell = |id: String| {
            div()
                .id(gpui::SharedString::from(id))
                .flex_shrink_0()
                .h(px(20.0 * s))
                .px(px(PILL_PAD * s))
                .flex()
                .items_center()
                .gap(px(4.0 * s))
                .rounded_full()
                .border_1()
                .border_color(p.foreground.opacity(0.10))
                .bg(p.foreground.opacity(0.04))
                .text_size(px(PROSE_SIZE * s))
                .line_height(px(18.0 * s))
                .whitespace_nowrap()
                .text_color(p.card_muted)
                .chat_cursor_pointer()
                .hover(|style| {
                    style
                        .bg(p.foreground.opacity(0.08))
                        .text_color(p.foreground)
                })
        };
        if fit == PillFit::Plus {
            let tips: Vec<String> = pills.iter().map(|pill| text(pill, "tip")).collect();
            let rows: Vec<Value> = pills
                .iter()
                .map(|pill| json!({ "label": text(pill, "tip"), "command": pill["command"] }))
                .collect();
            let tip = tips.join("\n");
            return vec![
                shell(format!("item-pills:{key}"))
                    .child(format!("+{}", pills.len()))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                    })
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let at = event.position();
                            let in_main = this
                                .open_main_window(cx)
                                .is_none_or(|main| main == window.window_handle());
                            if in_main {
                                this.show_chat_menu_at(rows.clone(), at, 260.0, window, cx);
                            } else {
                                this.show_chat_menu_in_window_at(
                                    rows.clone(),
                                    at,
                                    260.0,
                                    window,
                                    cx,
                                );
                            }
                        }),
                    )
                    .into_any_element(),
            ];
        }
        pills
            .iter()
            .enumerate()
            .map(|(index, pill)| {
                let (_, color) = status_look(&text(pill, "state"), p);
                let tip = text(pill, "tip");
                let command = pill["command"].clone();
                shell(format!("item-pill:{key}:{index}"))
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(PILL_DOT * s))
                            .rounded_full()
                            .bg(color),
                    )
                    .when(fit == PillFit::Full, |pill_div| {
                        pill_div.child(text(pill, "id"))
                    })
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.invoke(command.clone(), cx);
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// An opened ask row's line: its own work item's name, then, when one other item waits on
    /// its answer, "· <that item> waits on this", or "· N others wait" that opens the list of
    /// them. It stays one line: a name too long is cut with an ellipsis and whole in its tooltip,
    /// the other names giving way before the row's own item does, and the words and dots never
    /// do. Its other parts (the steps to follow) come after.
    ///
    /// CDXC:Coordinators 2026-11-10 DECISION:
    /// User, of a line that read "<item> · <item> waits on this" with its dot left hanging: only
    /// the item's name (the row's mark says whether it holds that item up); one other item that
    /// waits is named, more are counted; and the line is cut, never wrapped.
    pub(in crate::app::native_chat) fn item_line(
        &self,
        key: &str,
        row: &Value,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let s = p.scale;
        let chips: Vec<Value> = row["chips"].as_array().cloned().unwrap_or_default();
        let dot = || {
            div()
                .flex_shrink_0()
                .text_color(p.muted)
                .opacity(0.6)
                .child("\u{b7}")
                .into_any_element()
        };
        // A name with its stack icon, cut at the end when it must give way (`shrink`, against
        // the others' weights, down to `floor`) and whole in its tooltip; `command` makes it a
        // link. Another item's name gives way first but keeps a few words.
        let name = |id: String, label: String, shrink: f32, floor: f32, command: Value| {
            let tip = label.clone();
            div()
                .id(gpui::SharedString::from(id))
                .flex_shrink(shrink)
                .min_w(px(floor * s))
                .flex()
                .items_center()
                .gap(px(6.0 * s))
                .text_color(p.card_muted)
                .child(
                    svg()
                        .path("titlebar/stack.svg")
                        .size(px(14.0 * s))
                        .flex_shrink_0()
                        .text_color(p.muted),
                )
                .child(div().min_w_0().truncate().child(label))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(tip.clone()).build(window, cx)
                })
                .when(command.is_object(), |part| {
                    part.chat_cursor_pointer()
                        .hover(|style| style.text_color(p.foreground))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.invoke(command.clone(), cx);
                        }))
                })
                .into_any_element()
        };
        let mut parts = Vec::new();
        // The item pills on the answers row carry the item and what waits on it.
        let pilled = row["itemPills"]
            .as_array()
            .is_some_and(|pills| !pills.is_empty());
        for chip in chips
            .iter()
            .filter(|chip| text(chip, "kind") == "item" && !pilled)
        {
            parts.push(name(
                format!("dock-item:{key}"),
                text(chip, "label"),
                1.0,
                60.0,
                chip["command"].clone(),
            ));
        }
        let waited: Vec<Value> = if pilled {
            Vec::new()
        } else {
            row["waitedBy"].as_array().cloned().unwrap_or_default()
        };
        match waited.as_slice() {
            [] => {}
            [other] => {
                if !parts.is_empty() {
                    parts.push(dot());
                }
                parts.push(name(
                    format!("dock-waits:{key}"),
                    text(other, "title"),
                    8.0,
                    110.0,
                    other["command"].clone(),
                ));
                parts.push(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(p.card_muted)
                        .child("waits on this")
                        .into_any_element(),
                );
            }
            several => {
                if !parts.is_empty() {
                    parts.push(dot());
                }
                let rows: Vec<Value> = several
                    .iter()
                    .map(|other| {
                        json!({ "label": text(other, "title"), "command": other["command"] })
                    })
                    .collect();
                parts.push(
                    div()
                        .id(gpui::SharedString::from(format!("dock-waits:{key}")))
                        .role(gpui::Role::Button)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_color(p.card_muted)
                        .underline()
                        .chat_cursor_pointer()
                        .hover(|style| style.text_color(p.foreground))
                        .child(format!("{} others wait", several.len()))
                        .on_click(
                            cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                                cx.stop_propagation();
                                let at = event.position();
                                let in_main = this
                                    .open_main_window(cx)
                                    .is_none_or(|main| main == window.window_handle());
                                if in_main {
                                    this.show_chat_menu_at(rows.clone(), at, 240.0, window, cx);
                                } else {
                                    this.show_chat_menu_in_window_at(
                                        rows.clone(),
                                        at,
                                        240.0,
                                        window,
                                        cx,
                                    );
                                }
                            }),
                        )
                        .into_any_element(),
                );
            }
        }
        // The steps to follow, and any other part, after the names.
        for (index, chip) in chips
            .iter()
            .enumerate()
            .filter(|(_, chip)| text(chip, "kind") != "item")
        {
            parts.push(
                div()
                    .flex_shrink_0()
                    .child(self.work_card_part(chip, &format!("dock:{key}:{index}"), p, cx))
                    .into_any_element(),
            );
        }
        parts
    }

    /// A work item ask's title: one plain line cut at its end (`one_line`, a closed row or card),
    /// or wrapping (opened), with its references (`#562`, a Markdown link) clickable the way a
    /// question's are (`link_words`, from the core's `titleRuns`); a click on a link opens it
    /// only, never the row.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::native_chat) fn ask_title(
        &self,
        key: &str,
        title: &str,
        runs: &Value,
        one_line: bool,
        color: gpui::Hsla,
        size: f32,
        line_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ask_title_weighted(
            key,
            title,
            runs,
            one_line,
            FontWeight::NORMAL,
            color,
            size,
            line_height,
            p,
            cx,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::native_chat) fn ask_title_weighted(
        &self,
        key: &str,
        title: &str,
        runs: &Value,
        one_line: bool,
        weight: FontWeight,
        color: gpui::Hsla,
        size: f32,
        line_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        if !runs.is_array() {
            return div()
                .min_w_0()
                .text_size(px(size * s))
                .line_height(px(line_height * s))
                .font_weight(weight)
                .text_color(color)
                .when(one_line, |title| title.truncate())
                .when(!one_line, |title| title.whitespace_normal())
                .child(title.to_string())
                .into_any_element();
        }
        let words = self.link_words(
            &format!("ask-title:{key}"),
            super::link_words::LinkWords {
                plain: title.to_string(),
                runs,
                size,
                line_height,
                weight,
                color,
            },
            p,
            cx,
        );
        if !one_line {
            return words;
        }
        // One line: the words past the row's width wrap out of sight below it.
        div()
            .min_w_0()
            .h(px(line_height * s))
            .overflow_hidden()
            .child(words)
            .into_any_element()
    }

    /// A work item ask's description as the chat renders a message's text (`text_view_look`, the
    /// same Markdown view: its line breaks and paragraphs, bold, italic, code, links, lists, and
    /// `#562` linking to the project's GitHub), in the quieter colour at `size`, whole. Headings
    /// are bold lines at the text's size, and a table or picture shows as its plain text
    /// (`compact_markdown`).
    ///
    /// CDXC:Coordinators 2026-11-11 DECISION:
    /// User, of an ask's description drawn as one flat run: "no new lines or markdown rendering
    /// here which is wrong pls fix. also please make links like #562 clickable pls like we did in
    /// regular chat (we have code for this already)".
    ///
    /// CDXC:Coordinators 2026-11-11 DECISION:
    /// User, of the four-line cut and its Show more: "remove show more, they can collapse this
    /// item if they dont want to read it". An opened row or card shows its whole description; its
    /// own open and shut hides it. Supersedes the four lines then "more" rule.
    ///
    /// `real` is the words' real twin (`real<Field>`) while Broadcast mode masked them.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::app::native_chat) fn ask_markdown(
        &self,
        id: &str,
        words: &str,
        real: Option<&str>,
        color: gpui::Hsla,
        size: f32,
        line_height: f32,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.text_view_look_real(
            format!("ask-markdown:{id}"),
            compact_markdown(words),
            real.map(compact_markdown).as_deref(),
            &Value::Null,
            p,
            super::rich_markdown::TextLook {
                color,
                semibold: false,
                size,
                line_height,
                // An opened row's text keeps the arrow, links the hand.
                //
                // CDXC:Coordinators 2026-11-12 DECISION:
                // User: "make cursor shown on the text inside the card not show caret please".
                arrow: true,
                quiet_links: false,
            },
            cx,
        )
    }

    /// A dock row's right end: its age, and over it while the row (`hover`, closed or opened) is
    /// hovered the ⋯ that opens its menu (`row_menu`), as a board card's age and ⋯
    /// (coordinator_board/card.rs `age_slot`). The ⋯ stays while its menu is open. The slot keeps one
    /// width and height either way, so nothing moves when they swap.
    pub(in crate::app::native_chat) fn row_age_menu(
        &self,
        key: &str,
        age: &str,
        hover: &gpui::SharedString,
        row: &Value,
        ends_row: bool,
        p: &ChatAppearance,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let s = p.scale;
        let out = if ends_row { dock_trail_out() } else { 0.0 };
        let pinned = self.dock_row_menu_open(key);
        // It keeps its place beside the buttons while the row's Choices are open too.
        let shown = pinned || self.row_menu_open(key);
        let row = row.clone();
        let menu_key = key.to_owned();
        let (button_id, label, icon) = (
            format!("dock-row-menu:{key}"),
            "More actions",
            "titlebar/dots.svg",
        );
        div()
            .relative()
            .flex_shrink_0()
            .min_w(px((dock_trail_button() - out) * s))
            .h(px(PROSE_LINE_HEIGHT * s))
            .flex()
            .items_center()
            .justify_end()
            .child(
                div()
                    .text_color(p.muted)
                    .when(shown, |age| age.opacity(0.0))
                    .group_hover(hover.clone(), |style| style.opacity(0.0))
                    .child(age.to_string()),
            )
            .child(
                div()
                    .id(gpui::SharedString::from(button_id))
                    .role(gpui::Role::Button)
                    .aria_label(label)
                    .absolute()
                    .right(px(-out * s))
                    .top(px((PROSE_LINE_HEIGHT - dock_trail_button()) / 2.0 * s))
                    .size(px(dock_trail_button() * s))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0 * s))
                    .when(!shown, |dots| dots.opacity(0.0))
                    .when(pinned, |dots| dots.bg(p.foreground.opacity(0.08)))
                    .group_hover(hover.clone(), |style| style.opacity(1.0))
                    .chat_cursor_pointer()
                    .hover(|style| style.bg(p.foreground.opacity(0.08)))
                    .tooltip(move |window, cx| {
                        crate::app::screenshot_mode::tooltip(label).build(window, cx)
                    })
                    .child(svg().path(icon).size(px(14.0 * s)).text_color(p.card_muted))
                    .on_click(
                        cx.listener(move |this, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            let rows = Self::row_menu(&row);
                            this.show_dock_row_menu(rows, event.position(), window, cx);
                            this.board.dock_menu_row = this
                                .option_menu
                                .as_ref()
                                .map(|menu| (menu_key.clone(), menu.entity_id()));
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    /// Whether the ⋯ menu of the row `key` is open.
    pub(in crate::app::native_chat) fn dock_row_menu_open(&self, key: &str) -> bool {
        (self.board.dock_menu_row.as_ref()).is_some_and(|(row, menu)| {
            row == key && (self.option_menu.as_ref()).is_some_and(|open| open.entity_id() == *menu)
        })
    }

    /// Opens a dock row's menu at `at` with the app's dropdown, inside the window it was pressed
    /// in (the chat's, or the floating Work card's).
    pub(in crate::app::native_chat) fn show_dock_row_menu(
        &mut self,
        mut rows: Vec<Value>,
        at: gpui::Point<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut Context<Self>,
    ) {
        if rows.is_empty() {
            return;
        }
        for row in &mut rows {
            if row["command"]["type"] == "replyToSelection" && !row["command"]["at"].is_array() {
                row["command"]["at"] = json!([f32::from(at.x), f32::from(at.y)]);
            }
        }
        let in_main = self
            .open_main_window(cx)
            .is_none_or(|main| main == window.window_handle());
        // Reply in Recent names the thread it goes to, which needs the room.
        let named = (rows.iter()).any(|row| row["letter"].is_string());
        let widest = if named { 320.0 } else { 180.0 };
        if in_main {
            self.show_chat_menu_at(rows, at, widest, window, cx);
        } else {
            self.show_chat_menu_in_window_at(rows, at, widest, window, cx);
        }
    }

    /// Asks the page's gxserver how much of it is answered, at most every few seconds while its
    /// row is drawn, so a pick made in the page shows in the row's count.
    pub(in crate::app::native_chat) fn refresh_page_counts(
        &self,
        page_id: &str,
        cx: &mut Context<Self>,
    ) {
        let now = web_time::Instant::now();
        let due = self
            .board
            .page_counts_asked
            .borrow()
            .get(page_id)
            .is_none_or(|asked| now.duration_since(*asked) >= PAGE_COUNTS_EVERY);
        if !due {
            return;
        }
        self.board
            .page_counts_asked
            .borrow_mut()
            .insert(page_id.to_string(), now);
        let action = json!({ "type": "loadPageQuestionCounts", "pageId": page_id });
        let chat = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = chat.update(cx, |this, cx| this.invoke(action, cx));
        });
    }
}
