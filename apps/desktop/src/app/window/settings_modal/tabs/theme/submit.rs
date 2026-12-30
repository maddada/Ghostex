//! Submit to Community themes, from a saved theme's … menu in Your themes: a form under the strip
//! (theme name, the name shown on the card, one line about it, a picture of the window and the
//! "I made this theme" tick), then Open on GitHub, which asks gxserver for the issue
//! (`communitySubmit`), opens it in the browser and puts the window's picture on the clipboard.
//!
//! CDXC:Theming 2026-11-29 DECISION:
//! User: "when they submit a theme from the app no need for it to be a PR it can be just an issue posted against ghostex-extensions with the values and preferably a screenshot (their screenshot won't be used just as a preview for me to see before i accept it)". The form opens a new issue in maddada/Ghostex-extensions with the theme's name, author, line, mode and values filled in through the link; a link can't carry a picture, so the window's picture goes on the clipboard and the form says to paste it into the issue's Screenshot box. The picture is only the reviewer's preview. The tick stays here: nothing is sent until it is ticked.
//! SEE-ALSO: server/src/theme/ (`communitySubmit`), app/ghostex_capture/window_picture.rs (the picture).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    SizedButtonSize, SizedButtonVariant, checkbox_control, settings_sized_button,
    settings_text_input,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::{store_capture_app_window, store_copy_image, store_gxserver_rpc};
use super::ThemeTab;
use super::community::{SUBMIT_TIMEOUT, short_line};
use super::user_themes::SavedTheme;
use base64::Engine as _;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Image, ImageFormat, IntoElement, ObjectFit,
    ParentElement as _, Styled as _, StyledImage as _, Window, div, img, px,
};
use gpui_component::input::InputState;
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::Arc;

thread_local! {
    /// The name last typed for the card, offered again on the next submission in this app run.
    static LAST_AUTHOR: RefCell<String> = const { RefCell::new(String::new()) };
}

/// The window's picture for the reviewer.
#[derive(Default)]
enum Picture {
    #[default]
    None,
    Taking,
    Ready(Vec<u8>, Arc<Image>),
    /// Why there is none.
    Unavailable(String),
}

/// What gxserver answered: the issue opened, and the files to drag into it.
struct Sent {
    picture_copied: bool,
    screenshot_path: Option<PathBuf>,
    artwork_path: Option<PathBuf>,
}

/// The form of the saved theme being submitted.
#[derive(Default)]
pub(super) struct SubmitForm {
    theme: Option<String>,
    name: Option<Entity<InputState>>,
    author: Option<Entity<InputState>>,
    about: Option<Entity<InputState>>,
    consent: bool,
    picture: Picture,
    sending: bool,
    error: Option<String>,
    sent: Option<Sent>,
}

impl SubmitForm {
    /// The saved theme the form is open for.
    pub(super) fn theme(&self) -> Option<&str> {
        self.theme.as_deref()
    }
}

fn input_text(input: &Option<Entity<InputState>>, cx: &gpui::App) -> String {
    input
        .as_ref()
        .map(|input| input.read(cx).value().trim().to_string())
        .unwrap_or_default()
}

impl ThemeTab {
    /// Opens the form for saved theme `theme`; the picture is taken now when the theme is the
    /// look on screen.
    pub(super) fn start_submit(
        &mut self,
        theme: &SavedTheme,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let author = LAST_AUTHOR.with(|last| last.borrow().clone());
        let field = |value: String,
                     placeholder: &'static str,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            cx.new(|cx| {
                InputState::new(window, cx)
                    .default_value(value)
                    .placeholder(crate::app::window::native_modal_kit::tr_text(placeholder))
            })
        };
        self.submit = SubmitForm {
            theme: Some(theme.id.clone()),
            name: Some(field(theme.name.clone(), "Theme name", window, cx)),
            author: Some(field(author, "Your name", window, cx)),
            about: Some(field(
                String::new(),
                "Soft colours on a deep blue-grey",
                window,
                cx,
            )),
            ..SubmitForm::default()
        };
        if current {
            self.take_submit_picture(cx);
        }
        cx.notify();
    }

    /// The preview binary's `theme-submit`: the form for the first saved theme, as on screen.
    pub(super) fn preview_submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let values = self.store.read(cx).raw_values();
        if let Some(theme) = super::user_themes::saved_themes(&values).into_iter().next() {
            self.user_themes_manage(&theme.id);
            self.start_submit(&theme, true, window, cx);
        }
    }

    fn take_submit_picture(&mut self, cx: &mut Context<Self>) {
        self.submit.picture = Picture::Taking;
        let this = cx.weak_entity();
        store_capture_app_window(
            &self.store,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.submit.picture = match result {
                        Ok(bytes) if !bytes.is_empty() => {
                            let picture =
                                Arc::new(Image::from_bytes(ImageFormat::Png, bytes.clone()));
                            Picture::Ready(bytes, picture)
                        }
                        Ok(_) => Picture::Unavailable(
                            "Ghostex couldn\u{2019}t take a picture of the window.".to_string(),
                        ),
                        Err(reason) => Picture::Unavailable(reason),
                    };
                    cx.notify();
                });
            },
            cx,
        );
    }

    pub(super) fn close_submit(&mut self, cx: &mut Context<Self>) {
        self.submit = SubmitForm::default();
        cx.notify();
    }

    /// Open on GitHub: gxserver writes the issue link; the browser opens it and the picture goes
    /// on the clipboard. `light`: the appearance on screen, the one submitted (a look that follows
    /// the system has both).
    fn send_submit(&mut self, light: bool, cx: &mut Context<Self>) {
        let Some(theme) = self.submit.theme.clone() else {
            return;
        };
        let name = input_text(&self.submit.name, cx);
        let author = input_text(&self.submit.author, cx);
        let about = input_text(&self.submit.about, cx);
        if name.is_empty() || author.is_empty() || !self.submit.consent || self.submit.sending {
            return;
        }
        LAST_AUTHOR.with(|last| *last.borrow_mut() = author.clone());
        let picture = match &self.submit.picture {
            Picture::Ready(bytes, _) => Some(bytes.clone()),
            _ => None,
        };
        let mut params = json!({
            "op": "communitySubmit",
            "savedTheme": theme,
            "name": name,
            "author": author,
            "about": about,
            "mode": if light { "light" } else { "dark" },
        });
        if let Some(bytes) = &picture {
            params["screenshotBase64"] =
                Value::String(base64::engine::general_purpose::STANDARD.encode(bytes));
        }
        self.submit.sending = true;
        self.submit.error = None;
        cx.notify();
        let this = cx.weak_entity();
        let store = self.store.clone();
        store_gxserver_rpc(
            &self.store,
            "/api/themeSubmit",
            params,
            SUBMIT_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.submit.sending = false;
                    match result {
                        Ok(answer) => {
                            let Some(url) =
                                answer["issueUrl"].as_str().filter(|url| !url.is_empty())
                            else {
                                page.submit.error = Some(
                                    "Ghostex didn\u{2019}t answer with the issue.".to_string(),
                                );
                                cx.notify();
                                return;
                            };
                            cx.open_url(url);
                            let picture_copied = match picture {
                                Some(bytes) => {
                                    store_copy_image(&store, bytes, cx);
                                    true
                                }
                                None => false,
                            };
                            let path = |key: &str| {
                                answer[key]
                                    .as_str()
                                    .filter(|path| !path.is_empty())
                                    .map(PathBuf::from)
                            };
                            page.submit.sent = Some(Sent {
                                picture_copied,
                                screenshot_path: path("screenshotPath"),
                                artwork_path: path("artworkPath"),
                            });
                        }
                        Err(message) => page.submit.error = Some(short_line(&message)),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    /// The form (or, once sent, what to do in the browser) for saved theme `theme`.
    pub(super) fn submit_rows(
        &mut self,
        p: &SettingsPalette,
        theme: &SavedTheme,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = div()
            .text_size(px(13.0))
            .line_height(px(19.0))
            .font_weight(gpui::FontWeight::SEMIBOLD)
            .text_color(hsla(p.foreground))
            .child(ghostex_i18n::tr("Submit to Community themes"));
        let panel = v_flex()
            .w_full()
            .gap(px(12.0))
            .p(px(14.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(hsla(p.foreground_alpha(0.1)));
        let body = if let Some(sent) = &self.submit.sent {
            self.submit_sent(p, sent, cx)
        } else {
            self.submit_form(p, theme, current, window, cx)
        };
        panel.child(title).child(body).into_any_element()
    }

    fn submit_form(
        &mut self,
        p: &SettingsPalette,
        theme: &SavedTheme,
        current: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let muted = |text: String| {
            div()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(text))
        };
        let label = |text: &'static str| {
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(text))
        };
        let picture_line: AnyElement = match (&self.submit.picture, current) {
            (Picture::Ready(_, picture), _) => h_flex()
                .gap(px(10.0))
                .items_center()
                .child(
                    div()
                        .w(px(120.0))
                        .h(px(72.0))
                        .flex_shrink_0()
                        .rounded(px(7.0))
                        .overflow_hidden()
                        .border_1()
                        .border_color(hsla(p.foreground_alpha(0.1)))
                        .child(
                            img(picture.clone())
                                .size_full()
                                .object_fit(ObjectFit::Cover),
                        ),
                )
                .child(muted(
                    "A picture of your window now. Only the reviewer sees it.".to_string(),
                ))
                .into_any_element(),
            (Picture::Taking, _) => {
                muted("Taking a picture of your window\u{2026}".to_string()).into_any_element()
            }
            (Picture::Unavailable(reason), _) => muted(format!(
                "{} {}",
                ghostex_i18n::tr(reason),
                ghostex_i18n::tr("You can add a screenshot to the issue yourself.")
            ))
            .into_any_element(),
            (Picture::None, false) => {
                let id = theme.id.clone();
                h_flex()
                    .gap(px(10.0))
                    .items_center()
                    .child(div().flex_1().min_w_0().child(muted(ghostex_i18n::tr_args(
                        "Switch to {name} first so the picture shows it.",
                        &[("name", &theme.name)],
                    ))))
                    .child(settings_sized_button(
                        p,
                        "theme-submit-switch",
                        "Switch to it",
                        None,
                        None,
                        SizedButtonVariant::Secondary,
                        SizedButtonSize::Sm,
                        false,
                        None,
                        move |page: &mut Self, _window, cx| {
                            page.switch_to_saved_theme(&id, cx);
                            page.take_submit_picture(cx);
                        },
                        cx,
                    ))
                    .into_any_element()
            }
            (Picture::None, true) => muted("No picture yet.".to_string()).into_any_element(),
        };
        let field = |text: &'static str,
                     input: &Option<Entity<InputState>>,
                     window: &mut Window,
                     cx: &mut Context<Self>| {
            v_flex().w_full().gap(px(5.0)).child(label(text)).children(
                input
                    .as_ref()
                    .map(|input| settings_text_input(p, input, None, false, window, cx)),
            )
        };
        let name = self.submit.name.clone();
        let author = self.submit.author.clone();
        let about = self.submit.about.clone();
        let consent = self.submit.consent;
        let tick = checkbox_control(
            p,
            "theme-submit-consent",
            consent,
            Some(
                div()
                    .text_size(px(12.5))
                    .line_height(px(17.0))
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr(
                        "I made this theme or may share it, and its artwork too.",
                    ))
                    .into_any_element(),
            ),
            8.0,
            |page: &mut Self, checked, _window, cx| {
                page.submit.consent = checked;
                cx.notify();
            },
            cx,
        );
        let ready = consent
            && !input_text(&self.submit.name, cx).is_empty()
            && !input_text(&self.submit.author, cx).is_empty();
        let buttons = h_flex()
            .w_full()
            .justify_end()
            .gap(px(8.0))
            .child(settings_sized_button(
                p,
                "theme-submit-cancel",
                "Cancel",
                None,
                None,
                SizedButtonVariant::Outline,
                SizedButtonSize::Sm,
                false,
                None,
                |page: &mut Self, _window, cx| page.close_submit(cx),
                cx,
            ))
            .child(settings_sized_button(
                p,
                "theme-submit-send",
                if self.submit.sending {
                    "Opening\u{2026}"
                } else {
                    "Open on GitHub"
                },
                Some("modals/settings/brand-github.svg"),
                None,
                SizedButtonVariant::Primary,
                SizedButtonSize::Sm,
                !ready || self.submit.sending,
                None,
                {
                    let light = p.light;
                    move |page: &mut Self, _window, cx| page.send_submit(light, cx)
                },
                cx,
            ));
        v_flex()
            .w_full()
            .gap(px(12.0))
            .child(muted(
                "Ghostex opens a new issue on GitHub with this theme\u{2019}s colours filled in. Once it is accepted, everyone sees it under Community themes."
                    .to_string(),
            ))
            .child(picture_line)
            .child(field("Theme name", &name, window, cx))
            .child(field("Your name, as shown on the card", &author, window, cx))
            .child(field("One line about it", &about, window, cx))
            .child(tick)
            .when_some(self.submit.error.clone(), |this, error| {
                this.child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(17.0))
                        .text_color(hsla(p.destructive))
                        .child(crate::app::screenshot_mode::masked_string(error)),
                )
            })
            .child(buttons)
            .into_any_element()
    }

    fn submit_sent(&self, p: &SettingsPalette, sent: &Sent, cx: &mut Context<Self>) -> AnyElement {
        let line = |text: &'static str| {
            div()
                .text_size(px(12.5))
                .line_height(px(17.0))
                .text_color(hsla(p.muted))
                .child(crate::app::window::native_modal_kit::tr_text(text))
        };
        let mut buttons: Vec<AnyElement> = Vec::new();
        if let Some(path) = sent.screenshot_path.clone() {
            buttons.push(settings_sized_button(
                p,
                "theme-submit-show-picture",
                "Show the picture",
                Some("modals/settings/external-link.svg"),
                None,
                SizedButtonVariant::Secondary,
                SizedButtonSize::Sm,
                false,
                None,
                move |_: &mut Self, _window, cx| cx.reveal_path(&path),
                cx,
            ));
        }
        if let Some(path) = sent.artwork_path.clone() {
            buttons.push(settings_sized_button(
                p,
                "theme-submit-show-artwork",
                "Show the artwork",
                Some("modals/settings/external-link.svg"),
                None,
                SizedButtonVariant::Secondary,
                SizedButtonSize::Sm,
                false,
                None,
                move |_: &mut Self, _window, cx| cx.reveal_path(&path),
                cx,
            ));
        }
        buttons.push(settings_sized_button(
            p,
            "theme-submit-done",
            "Done",
            None,
            None,
            SizedButtonVariant::Outline,
            SizedButtonSize::Sm,
            false,
            None,
            |page: &mut Self, _window, cx| page.close_submit(cx),
            cx,
        ));
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .text_color(hsla(p.foreground))
                    .child(ghostex_i18n::tr("The issue is open in your browser.")),
            )
            .child(line(if sent.picture_copied {
                "Paste your screenshot into the Screenshot box, then press Create."
            } else {
                "Add a screenshot of your window if you like, then press Create."
            }))
            .when(sent.artwork_path.is_some(), |this| {
                this.child(line("Drag your artwork into the Artwork box too."))
            })
            .child(
                h_flex()
                    .w_full()
                    .flex_wrap()
                    .gap(px(8.0))
                    .justify_end()
                    .children(buttons),
            )
            .into_any_element()
    }
}
