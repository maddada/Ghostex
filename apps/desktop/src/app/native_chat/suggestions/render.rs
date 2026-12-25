use super::super::{
    appearance::{ChatAppearance, ChatFilledButton as _},
    state::NativeChatView,
};
use super::layout::SPEC;
use super::window::SuggestionPanel;
use crate::app::helpers::ThrottledAnimationExt as _;
use crate::app::native_chat::cursor::ChatCursor as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Window, div, point, px, rgb,
};
use serde_json::json;

impl Render for SuggestionPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.chat.read(cx).snapshot.clone();
        let inset = self
            .windowed
            .then(|| self.chat.read(cx).suggestions.card_in_window())
            .flatten();
        // Under window glass the child window blurs what is behind it (window.rs), so the card and
        // its rows take the frosted treatment; the maximized composer's inline panel stays opaque.
        let glass =
            self.windowed && crate::app::helpers::window_glass_active_for(Some(self.source));
        let p = ChatAppearance::current(&state).on_window_glass(glass);
        let s = p.scale;
        let spec = &*SPEC;
        let data = &state["suggestions"];
        let rows = data["rows"].as_array().cloned().unwrap_or_default();
        let selected = data["selected"].as_u64().unwrap_or(0) as usize;
        let (hover, echo) = {
            let list = &self.chat.read(cx).suggestions;
            (list.hover, list.hovered.contains(&selected))
        };
        if self.selected != Some(selected) {
            self.selected = Some(selected);
            /*
            CDXC:SessionChat 2026-10-06 WHY:
            The core's answer to a hover arrives a frame or more after the pointer moved, and scrolling to every new selection pulled the list back to the row hovered before the wheel moved it on, so scrolling while hovering fought the wheel. Only a selection the keyboard or an edit made scrolls into view.
            */
            if !echo {
                self.scroll
                    .scroll_to_item(selected + 1 + usize::from(data["status"].is_string()));
            }
        }
        let selected = hover.filter(|row| *row < rows.len()).unwrap_or(selected);
        let files = data["kind"] == "file";
        // The `+` list (gx-chat-core `transcript/session_mentions.rs`): each row leads with its
        // agent's logo, and a working session's state reads in the working amber.
        let sessions = data["kind"] == "session";
        // The `#` list (gx-chat-core `composer/pull_requests.rs`): two-line rows with the state's
        // icon first and its word last, and a note pinned under the rows.
        let pull_requests = data["kind"] == "pullRequest";
        /*
        CDXC:SessionChat 2026-09-23 DECISION:
        User: the `$`, `@` and `/` list "looks out of place" above the frosted composer ("can we make this look more fitting please?"): a heavy near-black card whose rows each carried their own outline, so the list read as separate black blocks with thick seams. Under window glass the card is the chat's frosted menu surface in a blurred window, its edge the composer's soft ink border, and the rows are one continuous list: no per-row outline, and the selected row is a wash of the menu's ink. Row corners still follow the 2026-09-19 rule (only the list's outer corners round). The opaque card keeps React's `bg-popover`, `bg-accent` and the legacy row outline.
        */
        // CDXC:Theming 2026-11-20 (helpers/chrome_palette.rs): the maximized composer's inline list
        // in a glass window is drawn over the transcript in the chat's own window, so it is the
        // chat's colour lifted toward white (`glass_lifted_from`) and its selected row the code
        // blocks' wash (`glass_wash`), never the opaque menu colour and #333333 that read as a
        // black card on the glass. Glass off, unchanged.
        let lifted =
            !self.windowed && crate::app::helpers::window_glass_active_for(Some(self.source));
        let popover = if glass {
            p.menu_surface()
        } else if lifted {
            crate::app::helpers::glass_lifted_from(p.background, p.light)
        } else {
            p.menu_opaque()
        };
        // A browser blurs nothing behind the list, so what is under it (a Live page, the Inbox) would
        // show through a thinned fill as sharp text.
        let popover = if cfg!(ghostex_web) {
            popover.alpha(1.0)
        } else {
            popover
        };
        let highlight: Hsla = if lifted {
            crate::app::helpers::glass_wash(p.light, 1.5)
        } else if glass {
            Hsla::from(rgb(if p.light { 0x000000 } else { 0xffffff })).opacity(if p.light {
                0.06
            } else {
                0.08
            })
        } else {
            rgb(if p.light { 0xf4f4f5 } else { 0x333333 }).into()
        };
        let outline = if glass {
            gpui::transparent_black()
        } else {
            row_outline()
        };
        let card_border = if glass { p.border } else { p.input_border };
        let inline = px(spec.padding_inline_px * s);
        let gap = px(spec.row_gap_px * s);
        let card_radius = spec.card_radius(s, glass);
        let row_radius = spec.row_radius(card_radius, s);
        let heading = data["heading"].as_str().unwrap_or_default().to_uppercase();
        // The list's heading, and a section's inside the `/` list (skills, custom commands, the
        // agent's built-in commands): small capitals in the muted colour.
        // The `@` list's model headings lead with their agent's logo (gx-chat-core
        // model_mentions.rs).
        let heading_row = |id: gpui::ElementId, text: String, icon: Option<&str>| {
            // GPUI text has no letter spacing, so React's `tracking-[0.14em]` is laid out one
            // glyph at a time, each followed by the same advance CSS adds after every letter.
            div()
                .id(id)
                .role(gpui::Role::Heading)
                .aria_label(text.clone())
                .flex()
                .items_center()
                .overflow_hidden()
                .when_some(icon, |row, icon| {
                    let (logo, color) =
                        super::super::markdown_links::session_pill_icon(icon, false, &p);
                    row.child(
                        gpui::svg()
                            .path(logo)
                            .size(px(spec.heading_font_size_px * s))
                            .flex_shrink_0()
                            .mr(px(5.0 * s))
                            .text_color(color),
                    )
                })
                .px(inline)
                .pt(px(spec.heading_padding_top_px * s))
                .pb(px(spec.heading_padding_bottom_px * s))
                .text_size(px(spec.heading_font_size_px * s))
                .line_height(px(spec.heading_line_height_px * s))
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_color(p.muted)
                .children(text.chars().map(|glyph| {
                    div()
                        .flex_shrink_0()
                        .mr(px(spec.heading_letter_spacing_px * s))
                        .child(glyph.to_string())
                }))
        };
        let mut body = div()
            .id("suggestion-list")
            .role(gpui::Role::ListBox)
            .aria_label(match data["kind"].as_str() {
                Some("slash") => "Slash commands",
                Some("skill") => "Available skills",
                Some("session") => "Agents",
                Some("boost") => "Boosts",
                Some("pullRequest") => "Pull requests",
                _ => "Project files",
            })
            .w_full()
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .p(px(spec.list_padding_px * s))
            .child(heading_row(
                "suggestion-heading".into(),
                heading.clone(),
                data["headingIcon"].as_str(),
            ));
        if let Some(status) = data["status"].as_str() {
            let retry = data["retry"] == true;
            body = body.child(
                div()
                    .id("suggestion-status")
                    .role(gpui::Role::Status)
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(gap)
                    .h(spec.status_height(retry, s))
                    .px(inline)
                    // React dimmed the loading and empty rows; the error keeps the popup's text colour.
                    .when(!retry, |row| row.text_color(p.muted))
                    .when(data["loading"] == true, |row| {
                        row.child(suggestion_spinner(px(spec.icon_px * s), p.muted))
                    })
                    .child(div().flex_1().min_w_0().truncate().child(status.to_owned()))
                    .when(retry, |row| {
                        // React's `<Button size="sm" variant="outline">`, now the neutral fill
                        // (CDXC:AppModal 2026-10-14 on `neutral_button_fills`).
                        row.child(
                            div()
                                .id("retry-skills")
                                .role(gpui::Role::Button)
                                .aria_label("Retry")
                                .chat_cursor_pointer()
                                .flex()
                                .flex_shrink_0()
                                .items_center()
                                .h(px(spec.retry_height_px * s))
                                .px(px(spec.retry_padding_inline_px * s))
                                .rounded(px(spec.retry_radius_px * s))
                                .border(px(spec.border_px))
                                .chat_filled(p.neutral_button_fills(), true)
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .child("Retry")
                                .on_mouse_down(
                                    gpui::MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        window.prevent_default();
                                        cx.stop_propagation();
                                        this.choose(json!({"type":"suggestionRetry"}), cx);
                                    }),
                                ),
                        )
                    }),
            );
        }
        for (index, row) in rows.into_iter().enumerate() {
            let label = row["label"].as_str().unwrap_or_default().to_owned();
            let detail = crate::hotkey_label::text_with_key_icons(
                row["detail"].as_str().unwrap_or_default(),
            );
            // Only the list's outer corners are rounded (sessionChatSuggestionRowCorners).
            let (round_top, round_bottom) = (row["roundTop"] == true, row["roundBottom"] == true);
            let logo = sessions.then(|| {
                let (logo, color) = super::super::markdown_links::session_pill_icon(
                    row["agentIcon"].as_str().unwrap_or_default(),
                    row["coordinator"] == true,
                    &p,
                );
                // A project's main coordinator: its crown in the sidebar's gold, in place of the
                // "Main" word (CDXC:Coordinators 2026-11-12 in gx-chat-core session_mentions.rs).
                let color = if row["mainCoordinator"] == true {
                    gpui::rgb(if p.light {
                        crate::app::native_sidebar::threads::MAIN_COORDINATOR_GOLD_LIGHT
                    } else {
                        crate::app::native_sidebar::threads::MAIN_COORDINATOR_GOLD_DARK
                    })
                    .into()
                } else {
                    color
                };
                (logo, color)
            });
            let working = row["working"] == true;
            let computer_mark =
                sessions
                    .then(|| row["serverId"].as_str())
                    .flatten()
                    .map(|server| {
                        (
                            crate::app::gx_chat::session_directory::computer_icon(server),
                            row["computer"].as_str().map(str::to_owned),
                        )
                    });
            let section = row["section"].as_str().map(str::to_uppercase);
            let section_icon = row["sectionIcon"].as_str().map(str::to_owned);
            // A model under its agent's heading draws no file icon.
            let file_row = files && !row["agentIcon"].is_string();
            // A folder row (gx-chat-core `project_folders`): the folder icon, "Folder" at its end.
            let folder_row = file_row && row["folder"] == true;
            let pull_request = pull_requests.then(|| {
                let state = row["state"].as_str().unwrap_or("open");
                (
                    pull_request_state_icon(state),
                    pull_request_state_color(state, &p),
                    row["number"].as_str().unwrap_or_default().to_owned(),
                    row["stateLabel"].as_str().unwrap_or_default().to_owned(),
                )
            });
            let option = div()
                .id(("suggestion", index))
                .role(gpui::Role::ListBoxOption)
                .aria_selected(index == selected)
                .aria_label(match &pull_request {
                    // A `#` row reads its number and state too (`#1081 Side panel fix, Open`).
                    Some((_, _, number, state_label)) => {
                        format!("{number} {label}, {state_label} {detail}")
                    }
                    None => format!("{label} {detail}"),
                })
                .flex()
                .items_center()
                .gap(gap)
                .w_full()
                .min_w_0()
                .h(if pull_requests {
                    spec.two_line_row_height(s)
                } else {
                    spec.row_height(s)
                })
                .px(inline)
                .when(round_top, |row| row.rounded_t(row_radius))
                .when(round_bottom, |row| row.rounded_b(row_radius))
                .border(px(spec.row_border_px))
                .border_color(outline)
                .chat_cursor_pointer()
                .when(index == selected, |row| row.bg(highlight))
                // A Boost (the `*` list) leads with the sparkles in the Boosts' gold (boosts.rs).
                .when(data["kind"] == "boost", |row| {
                    row.child(
                        gpui::svg()
                            .path("titlebar/sparkles.svg")
                            .size(px(spec.icon_px * s))
                            .flex_shrink_0()
                            .text_color(super::super::boosts::accent(p.light)),
                    )
                })
                .when(file_row, |row| {
                    row.child(
                        gpui::svg()
                            .path(if folder_row {
                                "titlebar/folder.svg"
                            } else {
                                "titlebar/file.svg"
                            })
                            .size(px(spec.icon_px * s))
                            .flex_shrink_0()
                            .text_color(p.muted),
                    )
                })
                .when_some(logo, |row, (logo, color)| {
                    row.child(
                        gpui::svg()
                            .path(logo)
                            .size(px(spec.icon_px * s))
                            .flex_shrink_0()
                            .text_color(color),
                    )
                })
                .when_some(pull_request, |row, (icon, color, number, state_label)| {
                    row.child(
                        gpui::svg()
                            .path(icon)
                            .size(px(spec.icon_px * s))
                            .flex_shrink_0()
                            .text_color(color),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .gap(px(spec.two_line_gap_px * s))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(6.0 * s))
                                    .min_w_0()
                                    .child(div().flex_shrink_0().text_color(p.muted).child(number))
                                    .child(div().min_w_0().truncate().child(label.clone())),
                            )
                            .when(!detail.is_empty(), |lines| {
                                lines.child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(spec.detail_font_size_px * s))
                                        .line_height(px(spec.detail_line_height_px * s))
                                        .text_color(p.muted)
                                        .child(detail.clone()),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(spec.detail_font_size_px * s))
                            .text_color(color)
                            .child(state_label),
                    )
                })
                .when(!pull_requests, |row| {
                    row.child(
                        div()
                            .min_w_0()
                            .truncate()
                            .map(|text| {
                                if sessions {
                                    text.flex_1()
                                } else {
                                    text.flex_shrink_0()
                                }
                            })
                            // A long name (`/plugin:skill`) widens its own row up to the phone's 60%.
                            .when(!files && !sessions, |text| {
                                text.min_w(px(spec.label_column_px * s))
                                    .max_w(gpui::relative(0.6))
                            })
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(sessions, |text| text.flex_none().max_w(px(160.0 * s)))
                            .text_color(if working {
                                rgb(super::super::chat_pills::ATTENTION_COLOR).into()
                            } else {
                                p.muted
                            })
                            .child(detail),
                    )
                })
                .when(folder_row, |row| {
                    row.child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(spec.detail_font_size_px * s))
                            .text_color(p.muted)
                            .child("Folder"),
                    )
                })
                // A `+` row ends with its computer's own icon, named on hover, while the list holds
                // more than one computer's sessions (CDXC:SessionChat 2026-12-03 in gx-chat-core
                // session_mentions.rs `session_choices`).
                .when_some(computer_mark, |row, (icon, name)| {
                    row.child(
                        div()
                            .id(("suggestion-computer", index))
                            .flex_shrink_0()
                            .when_some(name, |mark, name| {
                                mark.aria_label(name.clone()).tooltip(move |window, cx| {
                                    crate::app::screenshot_mode::tooltip(name.clone())
                                        .build(window, cx)
                                })
                            })
                            .child(icon.element_in(
                                spec.icon_px * s,
                                s,
                                p.muted,
                                crate::app::native_chat::fonts::CHAT_MONO,
                            )),
                    )
                })
                .on_mouse_move(cx.listener(move |this, _, _, cx| {
                    let core = this.selected;
                    let moved = this.chat.update(cx, |chat, cx| {
                        let list = &mut chat.suggestions;
                        if list.hover == Some(index) || list.hover.is_none() && core == Some(index)
                        {
                            return false;
                        }
                        list.hover = Some(index);
                        if !list.hovered.contains(&index) {
                            list.hovered.push(index);
                        }
                        chat.invoke(json!({"type":"suggestionHighlight","index":index}), cx);
                        true
                    });
                    if moved {
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.choose(json!({"type":"suggestionPick","index":index}), cx);
                    }),
                );
            // A section's heading rides in its first row's slot, so the list keeps one child per
            // row and `scroll_to_item` still finds the selected one.
            body = match section {
                Some(section) => body.child(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .child(heading_row(
                            ("suggestion-section", index).into(),
                            section,
                            section_icon.as_deref(),
                        ))
                        .child(option),
                ),
                None => body.child(option),
            };
        }
        let card = div()
            .rounded(card_radius)
            .border(px(spec.border_px))
            .border_color(card_border)
            .bg(popover)
            .children(crate::app::helpers::popup_window_backdrop(
                gpui::Corners::all(card_radius),
                popover,
                p.light,
            ))
            .text_color(p.foreground)
            .font_family(p.font)
            .text_size(px(spec.row_font_size_px * s))
            .line_height(px(spec.row_line_height_px * s))
            .overflow_hidden()
            .flex()
            .flex_col()
            .child(body)
            // The `#` list's note (the user's words, gx-chat-core `PULL_REQUEST_LIST_NOTE`), pinned
            // under the scrolling rows behind a hairline so it never scrolls away.
            .when_some(data["note"].as_str().map(str::to_owned), |card, note| {
                card.child(
                    div()
                        .id("suggestion-note")
                        .role(gpui::Role::Note)
                        .flex_shrink_0()
                        .h(spec.note_height(s))
                        .flex()
                        .items_center()
                        .px(inline + px(spec.list_padding_px * s))
                        .border_t(px(spec.border_px))
                        .border_color(card_border)
                        .text_size(px(spec.note_font_size_px * s))
                        .line_height(px(spec.note_line_height_px * s))
                        .text_color(p.muted)
                        .child(div().min_w_0().truncate().child(note)),
                )
            });
        match inset {
            Some(inset) => div()
                .size_full()
                .child(
                    card.absolute()
                        .left(inset.left())
                        .top(inset.top())
                        .w(inset.size.width)
                        .h(inset.size.height),
                )
                .into_any_element(),
            None => card.size_full().into_any_element(),
        }
    }
}

impl NativeChatView {
    /// The suggestions popup is open, so the pane paints its shadow (`render_suggestion_shadow`).
    pub(in crate::app::native_chat) fn suggestion_popup_open(&self) -> bool {
        self.suggestions.bounds.is_some()
    }

    /// CDXC:SessionChat 2026-09-19 WHY:
    /// React's list cast `shadow-xl` over the transcript and the top of the composer card. The popup's child window cannot paint it: the window would have to grow past the card, and that transparent margin would sit over the composer and the transcript and take their clicks, while the macOS window shadow outlines the card with a dark rim instead. The pane paints the shadow at the popup's frame as plain chrome with no hit area, and the popup's opaque card covers the part beneath it.
    pub(in crate::app::native_chat) fn render_suggestion_shadow(
        &self,
        p: &ChatAppearance,
    ) -> Option<AnyElement> {
        let card = self.suggestions.bounds?;
        let pane = self.bounds.get().origin;
        let s = p.scale;
        let spec = &*SPEC;
        let glass = crate::app::helpers::window_glass_active_for(self.main_window);
        Some(
            div()
                .absolute()
                .left(card.left() - pane.x)
                .top(card.top() - pane.y)
                .w(card.size.width)
                .h(card.size.height)
                .rounded(spec.card_radius(s, glass))
                .shadow(
                    spec.shadows
                        .iter()
                        .map(|layer| gpui::BoxShadow {
                            color: gpui::hsla(0.0, 0.0, 0.0, layer.alpha),
                            offset: point(px(0.0), px(layer.offset_y_px * s)),
                            // GPUI's blur radius is the Gaussian's sigma, CSS's is twice that.
                            blur_radius: px(layer.blur_px * s / 2.0),
                            spread_radius: px(layer.spread_px * s),
                            inset: false,
                        })
                        .collect(),
                )
                .into_any_element(),
        )
    }
}

/// Every React row was a bare `<button>`, so theme.css's legacy base outlined it with the app
/// theme's `--app-border`, whatever the chat's own theme: black at 12% under the plain light app
/// theme and white at 11% under every other one.
fn row_outline() -> Hsla {
    let snapshot = crate::shared_settings::shared_sidebar_settings_snapshot();
    if crate::app::helpers::gpui_app_modal_sidebar_theme_from_settings(snapshot.object())
        == "plain-light"
    {
        Hsla::from(rgb(0x000000)).opacity(0.12)
    } else {
        Hsla::from(rgb(0xffffff)).opacity(0.11)
    }
}

/// A `#` row's icon: the merge glyph for a merged pull request, the pull request glyph otherwise.
fn pull_request_state_icon(state: &str) -> &'static str {
    match state {
        "merged" => "titlebar/git-merge.svg",
        _ => crate::app::consts::TITLEBAR_ICON_GIT_PULL_REQUEST,
    }
}

/// A `#` row's state colour, GitHub's own: green open, purple merged, red closed, muted draft.
fn pull_request_state_color(state: &str, p: &ChatAppearance) -> Hsla {
    let (light, dark) = match state {
        "merged" => (0x8250df, 0xa371f7),
        "closed" => (0xcf222e, 0xf85149),
        "draft" => return p.muted,
        _ => (0x1a7f37, 0x3fb950),
    };
    rgb(if p.light { light } else { dark }).into()
}

/// React's `IconLoader2` beside "Loading skills…" and "Listing project files…", still when the
/// system asks for reduced motion.
fn suggestion_spinner(size: gpui::Pixels, color: gpui::Hsla) -> gpui::AnyElement {
    let glyph = gpui::svg()
        .path("titlebar/loader2.svg")
        .size(size)
        .flex_shrink_0()
        .text_color(color);
    if crate::app::helpers::gpui_macos_reduce_motion_enabled() {
        return glyph.into_any_element();
    }
    glyph
        .with_throttled_animation(
            "suggestion-loading-spinner",
            std::time::Duration::from_millis(900),
            |svg, delta| {
                svg.with_transformation(gpui::Transformation::rotate(gpui::radians(
                    delta * std::f32::consts::TAU,
                )))
            },
        )
        .into_any_element()
}
