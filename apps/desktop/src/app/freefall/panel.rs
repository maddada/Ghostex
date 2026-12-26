//! The Freefall panel: a small panel at the top right of the work area while Freefall is on, drawn
//! inside the main window (over the theme's blurred artwork, `floating_glass_backdrop`, and over a
//! web page's recent picture, `page_cover`). Its header names Freefall and what it is doing, with
//! the mode menu (Live or Ask, and Dry run, Background or Drive) and the button that turns
//! Freefall off; the body shows what was heard and done, or the install question; the footer has
//! Mute in Live, the text box and Hold to talk in Ask, and Stop.
//!
//! CDXC:Freefall 2026-12-15 DECISION: User (Q1656 note): "allow switching to the non-live mode anytime from the dialog (should be a smal dropdown or setting button that shows dropdown there". The mode is a small "Live ▾" / "Ask ▾" button in the header that opens the app's shared dropdown, which also holds the input mode and Settings.

use ghostex_gx_protocol::freefall::FreefallCuaDriver;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, FontWeight, Hsla, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div, px,
};
use gpui_component::input::{InputEvent, Textarea, TextareaState};
use gpui_component::{ElementExt as _, h_flex, v_flex};

use super::{FreefallPhase, FreefallRow, RowKind};
use crate::GhostexGpuiApp;
use crate::app::context_menu::GpuiContextMenu;
use crate::app::core::*;
use crate::app::element::page_cover::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::floating_glass::*;
use crate::app::helpers::os_cli::spaceo_status::*;
#[cfg(any(target_os = "macos", target_os = "linux"))]
use crate::app::helpers::remote::askpass_broker::*;
use crate::app::helpers::titlebar::chrome_colors::*;
use crate::app::helpers::titlebar::tooltips_and_popup_geometry::*;
use crate::app::helpers::window_glass::*;
use crate::app::render::workarea_header::anchor::*;
use crate::app::render::workarea_header::workarea_header_bottom_y;
use crate::app::screenshot_mode::*;
use crate::app::window::agent_update_password_modal::*;
use crate::app::window::crash_report_modal::*;
use crate::app::window::hey_ghostex_setup_modal::*;
use crate::app::window::native_modal_kit::controls::*;
use crate::app::window::native_modal_kit::palette::*;
use crate::app::window::native_modal_kit::scale::*;
use crate::app::window::resources_style::resource_glass_washes;
use crate::app::window::resources_style::*;
use crate::app::window::settings_modal::tabs::freefall::CuaDriverNotice;
use crate::app::window::space_editor_modal::*;
use crate::prelude::*;

const PANEL_WIDTH: f32 = 340.0;
const PANEL_MAX_BODY: f32 = 300.0;
const PANEL_RADIUS: f32 = 8.0;
/// Space between the panel and the work area's right edge and header.
const PANEL_MARGIN: f32 = 10.0;
const ICON_FREEFALL: &str = "titlebar/parachute.svg";

struct Colors {
    fill: Hsla,
    edge: Hsla,
    border: Hsla,
    ink: Hsla,
    text: Hsla,
    muted: Hsla,
    raised: Hsla,
    raised_hover: Hsla,
    bad: Hsla,
}

impl Colors {
    fn resolve() -> Self {
        let ink: Hsla = chrome_ink().into();
        let glass = window_glass_active();
        let washes = resource_glass_washes();
        Self {
            fill: popup_window_panel_surface(titlebar_background()),
            edge: titlebar_popup_menu_border_color(),
            border: if glass {
                washes.hairline.into()
            } else {
                ink.opacity(0.12)
            },
            ink,
            text: ink.opacity(0.94),
            muted: ink.opacity(0.58),
            raised: if glass {
                washes.raised.into()
            } else {
                ink.opacity(0.07)
            },
            raised_hover: if glass {
                washes.raised_hover.into()
            } else {
                ink.opacity(0.13)
            },
            bad: gpui::rgb(0xf87171).into(),
        }
    }
}

/// What the panel draws, copied from the app's state each frame.
struct View {
    phase: FreefallPhase,
    live: bool,
    muted: bool,
    listening: bool,
    input_mode: String,
    allow_drive: bool,
    background_available: bool,
    label: Option<String>,
    rows: Vec<FreefallRow>,
    partial: Option<FreefallRow>,
    missing_permissions: Vec<&'static str>,
    confirm: Option<super::FreefallConfirm>,
    cua_driver: Option<FreefallCuaDriver>,
}

pub(crate) struct FreefallPanel {
    app: WeakEntity<GhostexGpuiApp>,
    text_box: Entity<TextareaState>,
    scroll: ScrollHandle,
    shown_rows: usize,
    /// The mode button's place, so its menu opens under it.
    mode_trigger: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    _subscriptions: Vec<Subscription>,
}

/// The panel in its place: under the work area header, at the window's right.
pub(crate) fn panel_overlay(panel: Entity<FreefallPanel>) -> AnyElement {
    gpui::deferred(
        div()
            .absolute()
            .top(px(workarea_header_bottom_y() + PANEL_MARGIN))
            .right(px(PANEL_MARGIN + 4.0))
            .child(
                div()
                    .id("freefall-panel-in-window")
                    .relative()
                    .occlude()
                    .w(px(PANEL_WIDTH))
                    .child(crate::app::element::page_cover())
                    .child(panel),
            ),
    )
    .with_priority(20)
    .into_any_element()
}

/// The names macOS gives the lists Freefall is missing from, as this Mac's macOS spells them.
fn missing_words(missing: &[&'static str]) -> String {
    let names = ghostex_gx_protocol::remote_screen::macos_privacy_names(
        crate::app::helpers::gpui_macos_major(),
    );
    let names: Vec<_> = missing
        .iter()
        .map(|name| match *name {
            "Screen Recording" => names.screen_recording,
            "Accessibility" => names.accessibility,
            other => other,
        })
        .collect();
    match names.as_slice() {
        [first @ .., last] if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        _ => names.concat(),
    }
}

impl FreefallPanel {
    pub(crate) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let text_box = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 4)
                .submit_on_enter(true)
                .placeholder("Ask Freefall to do something…")
        });
        let enter = cx.subscribe_in(
            &text_box,
            window,
            |panel: &mut Self, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift: false, .. } = event {
                    panel.send_typed(window, cx);
                }
            },
        );
        Self {
            app,
            text_box,
            scroll: ScrollHandle::new(),
            shown_rows: 0,
            mode_trigger: Default::default(),
            _subscriptions: vec![enter],
        }
    }

    fn send_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.text_box.read(cx).value().to_string();
        if text.trim().is_empty() {
            return;
        }
        let sent = self
            .app
            .update(cx, |app, cx| app.send_freefall_text(text.trim(), cx))
            .unwrap_or(false);
        if sent {
            self.text_box
                .update(cx, |input, cx| input.set_value("", window, cx));
        }
    }

    fn view(&self, cx: &App) -> Option<View> {
        let app = self.app.upgrade()?;
        let state = &app.read(cx).freefall;
        Some(View {
            phase: state.phase.clone(),
            live: state.live,
            muted: state.muted,
            listening: state.listening,
            input_mode: state.input_mode.clone(),
            allow_drive: state.allow_drive,
            background_available: state.background_available,
            label: state.label.clone(),
            rows: state.rows.clone(),
            partial: state.partial.clone(),
            missing_permissions: state.missing_permissions.clone(),
            confirm: state.confirm.clone(),
            cua_driver: CuaDriverNotice::get(cx).cloned(),
        })
    }

    /// Runs `f` on the app.
    fn on_app(
        app: WeakEntity<GhostexGpuiApp>,
        f: impl Fn(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        move |_, cx| {
            let _ = app.update(cx, |app, cx| f(app, cx));
        }
    }

    fn status_text(view: &View) -> String {
        super::status_text_for(
            &view.phase,
            view.label.as_deref(),
            view.live,
            view.muted,
            view.listening,
        )
    }

    fn mode_menu(&self, view: &View) -> GpuiContextMenu {
        let app = self.app.clone();
        let set_live =
            |live: bool| Self::on_app(app.clone(), move |app, cx| app.set_freefall_live(live, cx));
        let set_mode = |mode: &'static str| {
            Self::on_app(app.clone(), move |app, cx| {
                app.set_freefall_input_mode(mode, cx)
            })
        };
        let mut menu = GpuiContextMenu::new()
            .menu_with_icon_check_callback(
                "Live: always listening",
                Some("titlebar/microphone.svg"),
                view.live,
                set_live(true),
            )
            .menu_with_icon_check_callback(
                "Ask: hold to talk or type",
                Some("titlebar/send.svg"),
                !view.live,
                set_live(false),
            )
            .separator()
            .menu_with_icon_check_callback(
                "Dry run",
                None,
                view.input_mode == "dry-run",
                set_mode("dry-run"),
            );
        // Not on Linux, and on Windows only with Keep to one app (`background_available`).
        if view.background_available {
            menu = menu.menu_with_icon_check_callback(
                "Background",
                None,
                view.input_mode == "background",
                set_mode("background"),
            );
        }
        if view.allow_drive {
            menu = menu.menu_with_icon_check_callback(
                "Drive",
                None,
                view.input_mode == "drive",
                set_mode("drive"),
            );
        }
        let settings = Self::on_app(app.clone(), |app, cx| {
            app.open_app_modal_from_bridge(
                serde_json::json!({ "modal": "settings", "type": "open", "initialTab": "freefall" }),
                cx,
            )
        });
        menu.separator().menu_with_icon_check_callback(
            "Settings…",
            Some("titlebar/settings.svg"),
            false,
            settings,
        )
    }

    fn header(&self, view: &View, colors: &Colors) -> AnyElement {
        let on = view.phase == FreefallPhase::On;
        let status = Self::status_text(view);
        let dot = if on && (view.live && !view.muted || view.listening) {
            colors.text
        } else if matches!(view.phase, FreefallPhase::Failed { .. }) {
            colors.bad
        } else {
            colors.muted
        };
        let mode_label = if view.live { "Live" } else { "Ask" };
        let menu = on.then(|| self.mode_menu(view));
        let app = self.app.clone();
        h_flex()
            .h(px(34.0))
            .px(px(10.0))
            .gap(px(8.0))
            .items_center()
            .flex_shrink_0()
            .border_b_1()
            .border_color(colors.border)
            .child(titlebar_svg_icon(ICON_FREEFALL, 15.0, colors.text))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child("Freefall"),
            )
            .child(div().size(px(6.0)).rounded_full().bg(dot))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .text_color(colors.muted)
                    .truncate()
                    .child(crate::app::screenshot_mode::masked_string(status)),
            )
            .when_some(menu, |this, menu| {
                let menu = std::rc::Rc::new(std::cell::RefCell::new(Some(menu)));
                let trigger = self.mode_trigger.clone();
                let bounds = self.mode_trigger.clone();
                this.child(
                    h_flex()
                        .id("freefall-mode-menu")
                        .role(gpui::Role::Button)
                        .aria_label(SharedString::new_static("Freefall mode"))
                        .h(px(24.0))
                        .px(px(8.0))
                        .gap(px(4.0))
                        .items_center()
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .bg(colors.raised)
                        .hover(|this| this.bg(colors.raised_hover))
                        .text_size(px(12.0))
                        .text_color(colors.text)
                        .child(mode_label)
                        .child(titlebar_svg_icon(
                            "titlebar/chevron-down.svg",
                            12.0,
                            colors.muted,
                        ))
                        .on_prepaint(move |painted, _, _| trigger.set(Some(painted)))
                        .on_click(move |_, window, cx| {
                            if let (Some(menu), Some(bounds)) =
                                (menu.borrow_mut().take(), bounds.get())
                            {
                                menu.toggle_below(bounds, window, cx);
                            }
                        }),
                )
            })
            .child(
                div()
                    .id("freefall-turn-off")
                    .role(gpui::Role::Button)
                    .aria_label(SharedString::new_static("Turn off Freefall"))
                    .size(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                    .hover(|this| this.bg(colors.raised_hover))
                    .tooltip(|window, cx| {
                        crate::app::screenshot_mode::tooltip("Turn off Freefall").build(window, cx)
                    })
                    .child(titlebar_svg_icon("titlebar/x.svg", 14.0, colors.muted))
                    .on_click(move |_, _, cx| {
                        let _ = app.update(cx, |app, cx| app.turn_freefall_off(cx));
                    }),
            )
            .into_any_element()
    }

    fn paragraph(text: impl Into<SharedString>, color: Hsla) -> AnyElement {
        div()
            .text_size(px(12.5))
            .line_height(px(18.0))
            .text_color(color)
            // A failure message can name a path or a host (CDXC:ScreenshotMode).
            .child(crate::app::screenshot_mode::masked_string(
                text.into().to_string(),
            ))
            .into_any_element()
    }

    fn button(
        id: &'static str,
        label: &'static str,
        primary: bool,
        colors: &Colors,
        on_press: impl Fn(&mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let (fill, hover, text) = if primary {
            (colors.ink.opacity(0.9), colors.ink, colors.fill)
        } else {
            (colors.raised, colors.raised_hover, colors.text)
        };
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(SharedString::new_static(label))
            .h(px(28.0))
            .px(px(12.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
            .bg(fill)
            .hover(move |this| this.bg(hover))
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(text)
            .child(label)
            .on_click(move |_, window, cx| on_press(window, cx))
            .into_any_element()
    }

    fn row(row: &FreefallRow, partial: bool, colors: &Colors) -> AnyElement {
        let (prefix, color, icon) = match row.kind {
            RowKind::You => (Some("You"), colors.text, None),
            RowKind::Freefall => (Some("Freefall"), colors.text, None),
            RowKind::Step { ok: true } => (
                None,
                colors.muted,
                Some(("titlebar/check.svg", colors.muted)),
            ),
            RowKind::Step { ok: false } => {
                (None, colors.muted, Some(("titlebar/x.svg", colors.bad)))
            }
            RowKind::Note => (None, colors.muted, None),
        };
        h_flex()
            .items_start()
            .gap(px(6.0))
            .when_some(icon, |this, (icon, color)| {
                this.child(
                    div()
                        .pt(px(2.0))
                        .child(titlebar_svg_icon(icon, 12.0, color)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.5))
                    .line_height(px(18.0))
                    .text_color(if partial { colors.muted } else { color })
                    .when(matches!(row.kind, RowKind::Step { .. }), |this| {
                        this.font_family(crate::app::window::native_modal_kit::MODAL_MONO_FONT)
                            .text_size(px(11.5))
                    })
                    .child(match prefix {
                        Some(prefix) => format!("{prefix}: {}", row.text),
                        None => row.text.clone(),
                    }),
            )
            .into_any_element()
    }

    fn body(&mut self, view: &View, colors: &Colors, cx: &mut Context<Self>) -> AnyElement {
        let app = self.app.clone();
        let content: Vec<AnyElement> = match &view.phase {
            FreefallPhase::Off => Vec::new(),
            FreefallPhase::Checking | FreefallPhase::Starting => {
                vec![Self::paragraph("Starting Freefall…", colors.muted)]
            }
            FreefallPhase::NeedsInstall { version } => vec![
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child(ghostex_i18n::tr("Install Freefall?"))
                    .into_any_element(),
                Self::paragraph(
                    format!(
                        "{} {}",
                        ghostex_i18n::tr_args(
                            "Ghostex downloads Freefall {version}, a version we checked, from GitHub and sets it up in its own folder.",
                            &[("version", version.as_str())],
                        ),
                        // What the install looks for (server/src/freefall/install.rs
                        // `check_platform_tools`, `git_program`, `python_missing_message`).
                        if cfg!(windows) {
                            ghostex_i18n::tr(
                                "It takes a few minutes and needs git, and Python 3.11 or uv.",
                            )
                        } else if cfg!(target_os = "linux") {
                            ghostex_i18n::tr(
                                "It takes a few minutes and needs git, PipeWire, and Python 3.11 or uv.",
                            )
                        } else {
                            ghostex_i18n::tr(
                                "It takes a few minutes and needs Apple's Command Line Tools, and Python 3.11 or uv.",
                            )
                        }
                    ),
                    colors.muted,
                ),
                Self::paragraph(
                    ghostex_i18n::tr(
                        "Freefall is made by Walid Boulanouar and contributors, MIT license.",
                    ),
                    colors.muted,
                ),
                h_flex()
                    .gap(px(8.0))
                    .justify_end()
                    .child(Self::button(
                        "freefall-not-now",
                        ghostex_i18n::tr("Not now"),
                        false,
                        colors,
                        Self::on_app(app.clone(), |app, cx| app.turn_freefall_off(cx)),
                    ))
                    .child(Self::button(
                        "freefall-install",
                        ghostex_i18n::tr("Install"),
                        true,
                        colors,
                        Self::on_app(app.clone(), |app, cx| app.install_freefall(cx)),
                    ))
                    .into_any_element(),
            ],
            FreefallPhase::Installing { step } => vec![
                Self::paragraph(format!("{step}…"), colors.text),
                Self::paragraph(
                    "Installing Freefall takes a few minutes the first time.",
                    colors.muted,
                ),
            ],
            FreefallPhase::Failed { message, lines } => {
                let mut items = vec![Self::paragraph(message.clone(), colors.text)];
                if !lines.is_empty() {
                    items.push(
                        div()
                            .p(px(8.0))
                            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                            .bg(colors.raised)
                            .font_family(crate::app::window::native_modal_kit::MODAL_MONO_FONT)
                            .text_size(px(11.0))
                            .text_color(colors.muted)
                            .children(lines.iter().map(|line| {
                                div()
                                    .child(crate::app::screenshot_mode::masked_string(line.clone()))
                            }))
                            .into_any_element(),
                    );
                }
                items.push(
                    h_flex()
                        .justify_end()
                        .child(Self::button(
                            "freefall-retry",
                            "Try again",
                            true,
                            colors,
                            Self::on_app(app.clone(), |app, cx| app.retry_freefall(cx)),
                        ))
                        .into_any_element(),
                );
                items
            }
            FreefallPhase::On => {
                let mut items = Vec::new();
                if !view.missing_permissions.is_empty() {
                    let message = if cfg!(target_os = "macos") {
                        format!(
                            "macOS blocks Freefall until you allow {}.",
                            missing_words(&view.missing_permissions)
                        )
                    } else if cfg!(windows) {
                        // Windows reports no grants; only a missing microphone shows here.
                        "Freefall can't find a microphone. Connect one, or allow desktop apps to use it in Settings > Privacy & security > Microphone, then turn Freefall on again.".to_string()
                    } else {
                        format!(
                            "Freefall needs {} for Ghostex. Allow it in System Settings > Privacy & Security, then turn Freefall on again.",
                            view.missing_permissions.join(", ")
                        )
                    };
                    items.push(Self::paragraph(message, colors.bad));
                    if cfg!(target_os = "macos") {
                        items.push(
                            h_flex()
                                .justify_end()
                                .child(Self::button(
                                    "freefall-allow",
                                    "Allow",
                                    true,
                                    colors,
                                    Self::on_app(app.clone(), |app, cx| {
                                        app.allow_freefall_on_mac(cx)
                                    }),
                                ))
                                .into_any_element(),
                        );
                    }
                }
                if view.rows.is_empty() && view.partial.is_none() {
                    items.push(Self::paragraph(
                        if view.live {
                            "Listening. Say what you want done."
                        } else {
                            "Hold to talk, or type what you want done."
                        },
                        colors.muted,
                    ));
                }
                items.extend(view.rows.iter().map(|row| Self::row(row, false, colors)));
                if let Some(partial) = &view.partial {
                    items.push(Self::row(partial, true, colors));
                }
                items
            }
        };
        if view.rows.len() != self.shown_rows {
            self.shown_rows = view.rows.len();
            self.scroll.scroll_to_bottom();
        }
        let _ = cx;
        div()
            .id("freefall-panel-body")
            .max_h(px(PANEL_MAX_BODY))
            .flex_shrink(1.0)
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .child(v_flex().p(px(12.0)).gap(px(8.0)).children(content))
            .into_any_element()
    }

    /// This computer's Cua driver is behind: one quiet card under the header, with the update's
    /// progress and result in its place. A step waiting for an answer comes first, so the card
    /// stays away while one shows.
    fn cua_driver_card(&self, view: &View, colors: &Colors) -> Option<AnyElement> {
        if view.phase != FreefallPhase::On || view.confirm.is_some() {
            return None;
        }
        let notice = view.cua_driver.as_ref()?;
        let dismiss = notice.dismiss_label().map(|label| {
            Self::button(
                "freefall-cua-driver-dismiss",
                label,
                false,
                colors,
                Self::on_app(self.app.clone(), |app, cx| app.dismiss_cua_driver(cx)),
            )
        });
        let update = notice.update_label().map(|label| {
            Self::button(
                "freefall-cua-driver-update",
                label,
                true,
                colors,
                Self::on_app(self.app.clone(), |app, cx| app.update_cua_driver(cx)),
            )
        });
        let buttons = dismiss.is_some() || update.is_some();
        Some(
            v_flex()
                .id("freefall-cua-driver")
                .role(gpui::Role::Group)
                .aria_label(SharedString::new_static(notice.title()))
                .flex_shrink_0()
                .p(px(12.0))
                .gap(px(4.0))
                .border_b_1()
                .border_color(colors.border)
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(colors.text)
                        .child(notice.title()),
                )
                .child(Self::paragraph(notice.body(), colors.muted))
                .when(buttons, |this| {
                    this.child(
                        h_flex()
                            .pt(px(4.0))
                            .gap(px(8.0))
                            .justify_end()
                            .children(dismiss)
                            .children(update),
                    )
                })
                .into_any_element(),
        )
    }

    /// A step Freefall asks about first (Linux and Windows; a Mac asks in Freefall's own overlay).
    fn confirm_card(&self, confirm: &super::FreefallConfirm, colors: &Colors) -> AnyElement {
        let answer = |approved: bool| {
            Self::on_app(self.app.clone(), move |app, cx| {
                app.answer_freefall_confirm(approved, cx)
            })
        };
        v_flex()
            .id("freefall-confirm")
            .role(gpui::Role::Group)
            .aria_label(SharedString::new_static("Freefall asks first"))
            .p(px(10.0))
            .gap(px(8.0))
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
            .border_1()
            .border_color(colors.border)
            .bg(colors.raised)
            .child(
                div()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(colors.text)
                    .child("Freefall asks first"),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .line_height(px(16.0))
                    .font_family(crate::app::window::native_modal_kit::MODAL_MONO_FONT)
                    .text_color(colors.muted)
                    .child(crate::app::screenshot_mode::masked_string(
                        confirm.summary.clone(),
                    )),
            )
            .child(
                h_flex()
                    .gap(px(8.0))
                    .justify_end()
                    .child(Self::button(
                        "freefall-confirm-deny",
                        "Don't allow",
                        false,
                        colors,
                        answer(false),
                    ))
                    .child(Self::button(
                        "freefall-confirm-allow",
                        "Allow",
                        true,
                        colors,
                        answer(true),
                    )),
            )
            .into_any_element()
    }

    fn footer(&self, view: &View, colors: &Colors) -> Option<AnyElement> {
        if view.phase != FreefallPhase::On {
            return None;
        }
        let app = self.app.clone();
        let confirm = view
            .confirm
            .as_ref()
            .filter(|_| !cfg!(target_os = "macos"))
            .map(|confirm| self.confirm_card(confirm, colors));
        let stop = Self::button(
            "freefall-stop",
            "Stop",
            false,
            colors,
            Self::on_app(app.clone(), |app, cx| app.stop_freefall_task(cx)),
        );
        let footer = v_flex()
            .px(px(12.0))
            .pb(px(10.0))
            .pt(px(8.0))
            .gap(px(8.0))
            .border_t_1()
            .border_color(colors.border)
            .children(confirm);
        if view.live {
            let muted = view.muted;
            let mute_label: &'static str = if muted { "Unmute" } else { "Mute" };
            let mute = div()
                .id("freefall-mute")
                .role(gpui::Role::Button)
                .aria_label(SharedString::new_static(mute_label))
                .size(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                .bg(if muted {
                    colors.bad.opacity(0.16)
                } else {
                    colors.raised
                })
                .hover(move |this| this.bg(colors.raised_hover))
                .tooltip(move |window, cx| {
                    crate::app::screenshot_mode::tooltip(mute_label).build(window, cx)
                })
                .child(titlebar_svg_icon(
                    if muted {
                        "titlebar/microphone-off.svg"
                    } else {
                        "titlebar/microphone.svg"
                    },
                    15.0,
                    if muted { colors.bad } else { colors.text },
                ))
                .on_click(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| app.set_freefall_muted(!muted, cx));
                });
            return Some(
                footer
                    .child(
                        h_flex()
                            .gap(px(8.0))
                            .items_center()
                            .child(mute)
                            .child(div().flex_1())
                            .child(stop),
                    )
                    .into_any_element(),
            );
        }
        let listening = view.listening;
        let talk_down = app.clone();
        let talk_up = app.clone();
        let talk_out = app.clone();
        let talk = h_flex()
            .id("freefall-hold-to-talk")
            .role(gpui::Role::Button)
            .aria_label(SharedString::new_static("Hold to talk"))
            .h(px(28.0))
            .px(px(10.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
            .bg(if listening {
                colors.raised_hover
            } else {
                colors.raised
            })
            .hover(move |this| this.bg(colors.raised_hover))
            .text_size(px(12.5))
            .text_color(colors.text)
            .child(titlebar_svg_icon(
                "titlebar/microphone.svg",
                14.0,
                colors.text,
            ))
            .child(if listening {
                "Listening…"
            } else {
                "Hold to talk"
            })
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                window.prevent_default();
                cx.stop_propagation();
                let _ = talk_down.update(cx, |app, cx| app.set_freefall_talking(true, cx));
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                let _ = talk_up.update(cx, |app, cx| app.set_freefall_talking(false, cx));
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                let _ = talk_out.update(cx, |app, cx| {
                    if app.freefall.listening {
                        app.set_freefall_talking(false, cx);
                    }
                });
            });
        Some(
            footer
                .child(
                    div()
                        .rounded(px(crate::app::window::native_modal_kit::UI_RADIUS_SMALL))
                        .border_1()
                        .border_color(colors.border)
                        .bg(colors.raised)
                        .px(px(8.0))
                        .py(px(4.0))
                        .text_size(px(12.5))
                        .text_color(colors.text)
                        .child(
                            Textarea::new(&self.text_box)
                                .appearance(false)
                                .bordered(false)
                                .caret_color(colors.text)
                                .text_size(px(12.5)),
                        ),
                )
                .child(
                    h_flex()
                        .gap(px(8.0))
                        .items_center()
                        .child(talk)
                        .child(div().flex_1())
                        .child(stop),
                )
                .into_any_element(),
        )
    }
}

impl Render for FreefallPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(view) = self.view(cx) else {
            return div().into_any_element();
        };
        let colors = Colors::resolve();
        let backdrop = floating_glass_active(window)
            .then(|| {
                floating_glass_backdrop(
                    gpui::Corners::all(px(PANEL_RADIUS)),
                    colors.fill,
                    chrome_uses_light_appearance(),
                )
            })
            .flatten();
        let header = self.header(&view, &colors);
        let cua_driver = self.cua_driver_card(&view, &colors);
        let body = self.body(&view, &colors, cx);
        let footer = self.footer(&view, &colors);
        // The panel never runs past the window's bottom: the transcript shrinks
        // and scrolls so a confirmation card's buttons stay on screen.
        let room =
            window.viewport_size().height - px(workarea_header_bottom_y() + 2.0 * PANEL_MARGIN);
        v_flex()
            .id("freefall-panel")
            .role(gpui::Role::Group)
            .aria_label(SharedString::new_static("Freefall"))
            .relative()
            .w(px(PANEL_WIDTH))
            .max_h(room)
            .overflow_hidden()
            .rounded(px(PANEL_RADIUS))
            .border_1()
            .border_color(colors.edge)
            .shadow_lg()
            .font_family(crate::ui_fonts::UI_FONT)
            .bg(if backdrop.is_some() {
                gpui::transparent_black()
            } else {
                colors.fill
            })
            .children(backdrop)
            .child(header)
            .children(cua_driver)
            .child(body)
            .children(footer)
            .into_any_element()
    }
}
