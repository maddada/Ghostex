use super::*;

impl GpuiAppToastWindow {
    fn set_hovered_switch_button(
        &mut self,
        button: &'static str,
        hovered: bool,
        cx: &mut gpui::Context<Self>,
    ) {
        let next = if hovered {
            Some(button)
        } else if self.hovered_switch_button == Some(button) {
            None
        } else {
            self.hovered_switch_button
        };
        if self.hovered_switch_button != next {
            self.hovered_switch_button = next;
            cx.notify();
        }
    }

    pub(super) fn render_switch_request_toast_content(
        &self,
        toast: &GpuiAppToast,
        sr: &GpuiSwitchRequestToast,
        colors: &GpuiAppToastColors,
        light: bool,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let icon_slug = sr.icon.as_deref().unwrap_or("");
        let icon_badge_bg: Hsla = if light {
            rgba(0x18181b0f).into()
        } else {
            rgba(0xffffff14).into()
        };
        let leading_icon = if let Some(path) = workspace_tab_agent_icon_path(icon_slug) {
            let accent = rgb(workspace_tab_agent_icon_accent_color(icon_slug));
            let icon_color: Hsla =
                if light && workspace_tab_agent_icon_accent_color(icon_slug) == 0xffffff {
                    rgb(0x18181b).into()
                } else {
                    accent.into()
                };
            let svg_size = (workspace_tab_agent_svg_size(icon_slug) + 2.0).min(15.0);
            div()
                .flex_shrink_0()
                .mt(px(1.0))
                .size(px(22.0))
                .rounded(px(6.0))
                .bg(icon_badge_bg)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    gpui::svg()
                        .path(path)
                        .size(px(svg_size))
                        .text_color(icon_color),
                )
                .into_any_element()
        } else {
            div()
                .flex_shrink_0()
                .mt(px(5.5))
                .size(px(7.0))
                .rounded_full()
                .bg(toast.level.dot_color(light))
                .into_any_element()
        };

        let primary_hotkey = switch_request_hotkey_label("acceptSwitchRequestToast");
        let external_hotkey = switch_request_hotkey_label("openSwitchRequestExternal");
        let show_primary_hotkey = self.hovered_switch_button == Some("primary");
        let show_external_hotkey = self.hovered_switch_button == Some("external");

        let primary_bg: Hsla = if light {
            rgba(0x00000029).into()
        } else {
            rgba(0xffffff33).into()
        };
        let primary_hover_bg: Hsla = if light {
            rgba(0x00000036).into()
        } else {
            rgba(0xffffff42).into()
        };
        let primary_fg: Hsla = if light {
            rgb(0x18181b).into()
        } else {
            rgb(0xf4f4f5).into()
        };
        let secondary_bg: Hsla = if light {
            rgba(0x18181b0d).into()
        } else {
            rgba(0xffffff14).into()
        };
        let secondary_hover_bg: Hsla = if light {
            rgba(0x18181b1a).into()
        } else {
            rgba(0xffffff22).into()
        };
        let secondary_border: Hsla = if light {
            rgba(0x18181b1f).into()
        } else {
            rgba(0xffffff24).into()
        };

        let app_primary = self.app.clone();
        let primary_tooltip = match &primary_hotkey {
            Some(hotkey) => format!("{} ({hotkey})", sr.primary_label),
            None => sr.primary_label.clone(),
        };
        let primary_button = div()
            .id("ghostex-gpui-switch-request-accept")
            .flex_shrink_0()
            .h(px(26.0))
            .px(px(10.0))
            .rounded(px(6.0))
            .bg(primary_bg)
            .text_color(primary_fg)
            .text_size(px(12.0))
            .font_weight(FontWeight::MEDIUM)
            .flex()
            .items_center()
            .gap(px(5.0))
            .cursor_pointer()
            .hover(move |button| button.bg(primary_hover_bg))
            .on_hover(cx.listener(|this, hovered, _, cx| {
                this.set_hovered_switch_button("primary", *hovered, cx);
            }))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(primary_tooltip.clone()).build(window, cx)
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |_this, _event: &MouseUpEvent, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                    let app = app_primary.clone();
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| {
                            app.accept_gpui_switch_request_toast(None, cx);
                        });
                    });
                }),
            )
            .child(sr.primary_label.clone())
            .when(show_primary_hotkey, |button| {
                button.when_some(primary_hotkey.clone(), |button, hotkey| {
                    button.child(
                        div()
                            .text_size(px(crate::hotkey_label::key_text_size(11.0)))
                            .text_color(primary_fg.opacity(0.72))
                            .child(hotkey),
                    )
                })
            });

        let text_column = div()
            .flex()
            .flex_col()
            .gap(px(GPUI_APP_TOAST_CONTENT_GAP))
            .flex_1()
            .min_w_0()
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(GPUI_APP_TOAST_TITLE_LINE_HEIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.title)
                    // Broadcast mode masks what toasts say; Copy details keeps the real text
                    // (CDXC:ScreenshotMode 2026-12-16 in app/screenshot_mode.rs).
                    .child(crate::app::screenshot_mode::masked_string(
                        toast.title.to_string(),
                    )),
            )
            .when_some(
                toast
                    .description
                    .clone()
                    .map(|text| crate::app::screenshot_mode::masked_string(text)),
                |column, description| {
                    column.child(
                        div()
                            .w_full()
                            .text_size(px(12.0))
                            .line_height(px(GPUI_APP_TOAST_DESCRIPTION_LINE_HEIGHT))
                            .text_color(colors.description)
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .child(description),
                    )
                },
            );

        // CDXC:SwitchRequests 2026-11-26 DECISION: User (Q5021 = B, Q5022 = A, #762): an
        // agent's page open gets "Always" after Open: it opens the page as Open does and turns
        // on "Let agents open and switch pages without asking" (Settings > Browser), so later
        // page opens come on screen without this toast. An extension's view counts as a page here
        // (CDXC:Extensions 2026-11-26 in server/src/extensions/open_view.rs, #772). Neutral; Open stays the one strong
        // button. Not on a remote computer's toast: the setting is read by the
        // gxserver the agent runs on, and this one only saves this computer's settings.
        // An extension's own ask has no Always: it would turn on opens without asking for
        // every agent (CDXC:Extensions 2026-11-26 WHY in server/src/extensions/open_view.rs).
        let extension_asks = sr
            .request
            .payload
            .get("requester")
            .and_then(|value| value.as_str())
            == Some("extension");
        // A background open's toast only says where the page went (W115, Q996): nothing to allow.
        let always_button = (sr.machine_id.is_none()
            && !extension_asks
            && sr.request.background_open != Some(true)
            && matches!(
                sr.request.action.as_str(),
                "openBrowser" | "openBrowserPane" | "openExtensionView"
            ))
        .then(|| {
            let app_always = self.app.clone();
            div()
                .id("ghostex-gpui-switch-request-always")
                .flex_shrink_0()
                .h(px(26.0))
                .px(px(10.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(secondary_border)
                .bg(secondary_bg)
                .text_color(colors.title)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .flex()
                .items_center()
                .cursor_pointer()
                .hover(move |button| button.bg(secondary_hover_bg))
                .tooltip(|window, cx| {
                    crate::app::screenshot_mode::tooltip(
                        "Open, and open agents' pages without asking from now on",
                    )
                    .build(window, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |_this, _event: &MouseUpEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        let app = app_always.clone();
                        cx.defer(move |cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.always_accept_gpui_switch_request_toast(cx);
                            });
                        });
                    }),
                )
                .child(ghostex_i18n::tr("Always"))
        });
        if sr.external_url.is_some() {
            // CDXC:SwitchRequests 2026-11-26 DECISION: User (Q5026 = A, Q5027 = A, #762): the
            // Open external button became an External browser switch at the left of the row
            // (toast-toggle.html). It is "Agents open pages in" (on = My default browser, off =
            // Ghostex Browser), saved as it flips, and Open and Always honour it. A remote
            // computer's toast flips it for that toast only: this app saves this computer's
            // settings. The `openSwitchRequestExternal` hotkey flips it.
            let app_external = self.app.clone();
            let external_on = sr.external_browser;
            let external_tooltip = match &external_hotkey {
                Some(hotkey) => format!("Open agents' pages in your default browser ({hotkey})"),
                None => "Open agents' pages in your default browser".to_string(),
            };
            let (track_bg, track_border, knob_bg): (Hsla, Hsla, Hsla) = match (external_on, light) {
                (true, true) => (
                    rgb(0x262626).into(),
                    gpui::transparent_black(),
                    rgb(0xffffff).into(),
                ),
                (true, false) => (
                    rgb(0xe5e5e5).into(),
                    gpui::transparent_black(),
                    rgb(0x171717).into(),
                ),
                (false, _) => (secondary_bg, secondary_border, colors.description),
            };
            let external_switch = div()
                .id("ghostex-gpui-switch-request-external")
                .flex_shrink_0()
                .h(px(26.0))
                .flex()
                .items_center()
                .gap(px(7.0))
                .text_color(colors.title)
                .text_size(px(12.0))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .on_hover(cx.listener(|this, hovered, _, cx| {
                    this.set_hovered_switch_button("external", *hovered, cx);
                }))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(external_tooltip.clone()).build(window, cx)
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_this, _event: &MouseDownEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(move |_this, _event: &MouseUpEvent, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                        let app = app_external.clone();
                        cx.defer(move |cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.toggle_gpui_switch_request_external_browser(cx);
                            });
                        });
                    }),
                )
                .child(
                    div()
                        .relative()
                        .flex_shrink_0()
                        .w(px(26.0))
                        .h(px(16.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(track_border)
                        .bg(track_bg)
                        .child(
                            div()
                                .absolute()
                                .top(px(1.0))
                                .left(px(if external_on { 11.0 } else { 1.0 }))
                                .size(px(12.0))
                                .rounded(px(3.5))
                                .bg(knob_bg),
                        ),
                )
                .child(ghostex_i18n::tr("External browser"))
                .when(show_external_hotkey, |button| {
                    button.when_some(external_hotkey.clone(), |button, hotkey| {
                        button.child(
                            div()
                                .text_size(px(crate::hotkey_label::key_text_size(11.0)))
                                .text_color(colors.description)
                                .child(hotkey),
                        )
                    })
                });
            div()
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(9.0))
                        .child(leading_icon)
                        .child(text_column),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(6.0))
                        .child(external_switch)
                        .child(div().flex_1())
                        .child(primary_button)
                        .children(always_button),
                )
                .into_any_element()
        } else {
            div()
                .flex()
                .items_center()
                .gap(px(9.0))
                .child(leading_icon)
                .child(text_column)
                .child(primary_button)
                .children(always_button)
                .into_any_element()
        }
    }

    pub(super) fn render_switch_request_countdown_bar(
        toast: &GpuiAppToast,
        sr: &GpuiSwitchRequestToast,
        light: bool,
    ) -> AnyElement {
        let total = toast.duration_ms.max(1) as f32;
        let start_fraction = (sr.remaining_ms as f32 / total).clamp(0.0, 1.0);
        let track_color: Hsla = if light {
            rgba(0x18181b12).into()
        } else {
            rgba(0xffffff14).into()
        };
        let fill_color: Hsla = if light {
            rgba(0x2563ebcc).into()
        } else {
            rgba(0x60a5fae0).into()
        };
        let fill = if sr.paused {
            div()
                .h_full()
                .w(relative(start_fraction))
                .bg(fill_color)
                .into_any_element()
        } else {
            div()
                .h_full()
                .bg(fill_color)
                .with_throttled_animation(
                    gpui::ElementId::Name(
                        format!(
                            "switch-request-countdown-{}-{}",
                            toast.epoch, sr.remaining_ms
                        )
                        .into(),
                    ),
                    std::time::Duration::from_millis(sr.remaining_ms.max(1)),
                    move |bar, phase| {
                        let fraction = (start_fraction * (1.0 - phase)).clamp(0.0, 1.0);
                        bar.w(relative(fraction))
                    },
                )
                .into_any_element()
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(2.0))
            .bg(track_color)
            .child(fill)
            .into_any_element()
    }
}
