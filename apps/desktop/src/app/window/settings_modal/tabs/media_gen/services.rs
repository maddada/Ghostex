//! What makes the pictures, in two lists that never mix: the plans the user already pays for
//! (Codex, Antigravity, each through its own CLI) and the services their key pays per picture
//! (OpenRouter, fal.ai, Google AI Studio), with the form a key is pasted in.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::word_width::settings_text_width;
use super::super::super::fields::{
    ButtonVariant, ListItemStatus, MenuRow, MoreMenu, RoomSide, ServiceRow, card_inset, dollars,
    info_button, open_page, room_for, service_link, service_mark, settings_button, settings_icon,
    settings_more_menu, settings_section, settings_text_input, spent_dollars, switch_control,
};
use super::super::super::palette::SettingsPalette;
use super::super::super::store::store_gxserver_rpc;
use super::super::accounts::widgets::account_logo;
use super::snapshot::{Service, Snapshot};
use super::{KeyForm, LINE, MediaGenTab, OpenForm, control_to_come, words_to_come};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AppContext as _, Context, Div, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, Window, div, px,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::{h_flex, v_flex};
use serde_json::json;
use std::time::Duration;

const ICON_KEY: &str = "modals/settings/key.svg";
const ICON_SHIELD: &str = "modals/settings/shield-check.svg";
const ICON_ARROW: &str = "modals/settings/arrow-up-right.svg";
/// What a key's row offers: for a service without a key, and for a saved key that can't be read.
const KEY_BUTTONS: [&str; 2] = ["Add Key…", "Paste Key…"];
/// What a button holds beside its words: borders and sides.
const KEY_BUTTON_AROUND: f32 = 2.0 + 2.0 * 12.0;
const SAVE_KEY_TIMEOUT: Duration = Duration::from_secs(90);

/// A service that is paid per picture with the user's own key.
pub(super) struct KeyService {
    pub(super) id: &'static str,
    pub(super) name: &'static str,
    homepage: &'static str,
    /// Where a key is made.
    key_page: &'static str,
    /// What a key looks like, or the 1Password address it is read from.
    placeholder: &'static str,
    about: [&'static str; 2],
    /// Its line while it has no key.
    no_key: &'static str,
}

pub(super) const KEY_SERVICES: [KeyService; 3] = [
    KeyService {
        id: "openrouter",
        name: "OpenRouter",
        homepage: "https://openrouter.ai",
        key_page: "https://openrouter.ai/settings/keys",
        placeholder: "sk-or-… or op://vault/item/field",
        about: [
            "Pictures, edits, videos and sounds from more than 50 models, like Nano Banana, GPT Image, FLUX, Veo, Kling and ElevenLabs, with one key.",
            "You add credit on its website, and each picture, video or sound takes from it.",
        ],
        no_key: "One key for more than 50 models",
    },
    KeyService {
        id: "fal",
        name: "fal.ai",
        homepage: "https://fal.ai",
        key_page: "https://fal.ai/dashboard/keys",
        placeholder: "key_id:key_secret or op://vault/item/field",
        about: [
            "Quick FLUX pictures, exact edits with FLUX Kontext, videos from Kling, Wan and Veo, and ElevenLabs voices, sound effects and music.",
            "You add credit on its website, and each picture, video or sound takes from it.",
        ],
        no_key: "Has the cheapest drafts, under 1 cent",
    },
    KeyService {
        id: "gemini",
        name: "Google AI Studio",
        homepage: "https://aistudio.google.com",
        key_page: "https://aistudio.google.com/apikey",
        placeholder: "AIza… or op://vault/item/field",
        about: [
            "Nano Banana pictures and edits, Veo videos, Gemini voices and Lyria music, straight from Google.",
            "Personal Google AI Pro and Ultra plans include some credit each month, which you claim in AI Studio.",
        ],
        no_key: "Google AI Pro and Ultra include some credit each month",
    },
];

pub(super) fn key_service(id: &str) -> Option<&'static KeyService> {
    KEY_SERVICES.iter().find(|service| service.id == id)
}

/// A plan whose own CLI makes pictures: gxserver's id, its line in use (after "Ready · " and the
/// like), and its line for someone who hasn't set anything up.
struct Plan {
    id: &'static str,
    name: &'static str,
    with: fn() -> &'static str,
    start_with: &'static str,
}

const PLANS: [Plan; 2] = [
    Plan {
        id: "antigravity",
        name: "Antigravity",
        with: || ghostex_i18n::tr("pictures and edits with your Antigravity plan"),
        start_with: "Pictures and edits with your Antigravity plan",
    },
    Plan {
        id: "codex",
        name: "Codex",
        with: || ghostex_i18n::tr("pictures, edits and sounds with your ChatGPT plan"),
        start_with: "Pictures, edits and sounds with ChatGPT Plus or Pro",
    },
];

/// An agent whose plan makes pictures.
pub(super) fn is_plan(agent: &str) -> bool {
    PLANS.iter().any(|plan| plan.id == agent)
}

/// What a status dot takes before its line, with the gap after it (`ServiceRow`).
const STATUS_DOT: f32 = 6.0 + 7.0;
/// The two lines of a price: their size and height (`ServiceRow`).
const PRICE_LINES: [(f32, f32); 2] = [(14.0, 18.9), (12.0, 16.0)];

const PAY: &str = "With your own key. The service bills you, not Ghostex.";

impl MediaGenTab {
    pub(super) fn plans_section(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rows = PLANS
            .iter()
            .filter_map(|plan| {
                let service = media.service(plan.id)?;
                Some(self.plan_row(p, media, plan, service, window, cx))
            })
            .collect();
        settings_section(
            p,
            "In your plans",
            Some("Costs nothing extra, but counts toward your plan's own limits.".into()),
            None,
            rows,
        )
    }

    /// The row of a plan. Whether an installed one is signed in is said seconds later, so the row
    /// has the room for either from the start: a button goes under the text in a narrow window.
    fn plan_row(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        plan: &'static Plan,
        service: &Service,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let row = self.plan_row_as_said(p, media, plan, service, window, cx);
        if !service.configured {
            return row;
        }
        let signed_out = service.enabled && service.signed_in == Some(false);
        let other = Service {
            enabled: true,
            signed_in: Some(signed_out),
            ..service.clone()
        };
        let other = self.plan_row_as_said(p, media, plan, &other, window, cx);
        // From the top, so the name stays when one of the two needs a line less.
        room_for(RoomSide::Start, Some(row), vec![other])
            .w_full()
            .into_any_element()
    }

    fn plan_row_as_said(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        plan: &'static Plan,
        service: &Service,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let signing_in = self
            .sign_in
            .as_ref()
            .is_some_and(|step| step.agent == plan.id);
        let line = |state: &str| format!("{} · {}", ghostex_i18n::tr(state), (plan.with)());
        let (status, state, action) = if signing_in {
            (
                Some(ListItemStatus::Neutral),
                "Finish signing in in your browser".to_string(),
                self.stop_sign_in_button(p, plan.id, cx),
            )
        } else if !service.configured {
            (
                None,
                line("Not installed"),
                self.set_up_button(p, media, plan, service, cx),
            )
        } else if service.enabled && service.signed_in == Some(false) {
            (
                Some(ListItemStatus::Warning),
                line("Signed out"),
                self.set_up_button(p, media, plan, service, cx),
            )
        } else {
            let on = service.enabled;
            let key = if plan.id == "codex" {
                "codexEnabled"
            } else {
                "antigravityEnabled"
            };
            let control = switch_control(
                p,
                SharedString::from(format!("media-gen-plan-{}", plan.id)),
                plan.name,
                on,
                false,
                None,
                move |page: &mut Self, next, _window, cx| {
                    page.change_config(json!({ (key): next }), cx);
                },
                cx,
            );
            // In the room of "Sign In…", so the name and its line stand in the same place with both.
            let sign_in = self.set_up_button(p, media, plan, service, cx);
            let control = control_to_come(p, self.waiting(), control.into_row_parts().0);
            let control = room_for(RoomSide::End, Some(control), vec![sign_in]);
            (
                Some(if on {
                    ListItemStatus::Success
                } else {
                    ListItemStatus::Neutral
                }),
                line(if on { "Ready" } else { "Off" }),
                control.into_any_element(),
            )
        };
        let row = ServiceRow::new(
            format!("media-gen-plan-row-{}", plan.id),
            account_logo(p, plan.id, 18.0),
            plan.name,
            state.clone(),
        )
        .action(action);
        if self.waiting() {
            return row
                .line_to_come(words_to_come(p, state, STATUS_DOT, LINE, window))
                .render(p);
        }
        row.status(status).render(p)
    }

    /// "Set Up…" for a plan whose app isn't there, "Sign In…" for one that is signed out.
    fn set_up_button(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        plan: &'static Plan,
        service: &Service,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let installed = service.configured;
        let elsewhere = media.kept_elsewhere().map(|main| main.server_id.clone());
        settings_button(
            p,
            SharedString::from(format!("media-gen-set-up-{}", plan.id)),
            if installed { "Sign In…" } else { "Set Up…" },
            None,
            ButtonVariant::Outline,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.set_up_plan(plan.id, installed, elsewhere.as_deref(), cx);
            },
            cx,
        )
    }

    pub(super) fn keys_section(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let rows = self.key_rows(p, media, window, cx);
        settings_section(
            p,
            "Pay per picture, video or sound",
            Some(PAY.into()),
            None,
            rows,
        )
    }

    /// What someone starts with who has set nothing up: a plan they may already have, then the
    /// services that are paid per picture, and that nothing costs more than they said.
    pub(super) fn start_sections(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Option<Div>; 2] {
        let plans = PLANS
            .iter()
            .rev()
            .filter_map(|plan| {
                let service = media.service(plan.id)?;
                let signing_in = self
                    .sign_in
                    .as_ref()
                    .is_some_and(|step| step.agent == plan.id);
                // Set up somewhere else while the page is open: the row says so in its place.
                let set_up = service.configured && service.signed_in != Some(false);
                if signing_in || set_up {
                    return Some(self.plan_row(p, media, plan, service, window, cx));
                }
                let set_up = self.set_up_button(p, media, plan, service, cx);
                Some(
                    ServiceRow::new(
                        format!("media-gen-plan-row-{}", plan.id),
                        account_logo(p, plan.id, 18.0),
                        plan.name,
                        plan.start_with,
                    )
                    .action(control_to_come(p, self.waiting(), set_up))
                    .render(p),
                )
            })
            .collect();
        let mut keys = self.key_rows(p, media, window, cx);
        keys.push(no_surprises(p, media, self.waiting(), window));
        [
            settings_section(
                p,
                "Use a plan you already have",
                Some("The easiest start. Costs nothing extra, but makes no video.".into()),
                None,
                plans,
            ),
            settings_section(
                p,
                "Or pay per picture, video or sound",
                Some(
                    format!(
                        "{} {}",
                        ghostex_i18n::tr("Makes everything, also video."),
                        ghostex_i18n::tr(PAY)
                    )
                    .into(),
                ),
                None,
                keys,
            ),
        ]
    }

    fn key_rows(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut rows = Vec::new();
        for service in &KEY_SERVICES {
            let known = media.service(service.id).cloned().unwrap_or_default();
            rows.push(self.key_row(p, media, service, &known, window, cx));
            match &self.form {
                Some(OpenForm::Key(form)) if form.service.id == service.id => {
                    rows.push(self.key_form(p, media, window, cx));
                }
                Some(OpenForm::RemoveKey(id)) if *id == service.id => {
                    rows.push(self.remove_key_form(p, service, cx));
                }
                _ => {}
            }
        }
        rows
    }

    fn key_row(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        service: &'static KeyService,
        known: &Service,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = service_link(
            p,
            format!("media-gen-homepage-{}", service.id),
            service.name,
            service.homepage,
            &self.store,
            cx,
        );
        let info = info_button(
            p,
            SharedString::from(format!("media-gen-about-{}", service.id)),
            ghostex_i18n::tr_args("About {name}", &[("name", service.name)]),
            service.about.iter().map(|line| (*line).into()).collect(),
            window,
            cx,
        );
        let (status, line) = if known.unreadable {
            (
                Some(ListItemStatus::Warning),
                ghostex_i18n::tr("Needs its key again").to_string(),
            )
        } else if known.configured {
            let from = if known.reference.is_some() {
                "Key from 1Password"
            } else {
                "Key saved"
            };
            let from = ghostex_i18n::tr(from);
            let month = media
                .month_by_provider
                .get(service.id)
                .copied()
                .filter(|usd| *usd > 0.0 && !crate::app::screenshot_mode::screenshot_mode_on());
            (
                Some(ListItemStatus::Success),
                match month {
                    Some(usd) => ghostex_i18n::tr_args(
                        "{key} · {amount} this month",
                        &[("key", from), ("amount", &spent_dollars(usd))],
                    ),
                    None => from.to_string(),
                },
            )
        } else {
            (None, ghostex_i18n::tr(service.no_key).to_string())
        };
        // On the start page no service has a key; only what one costs is still to come.
        let waiting = self.waiting();
        let unread = waiting && !media.first_visit();
        let adding =
            matches!(&self.form, Some(OpenForm::Key(form)) if form.service.id == service.id);
        let action = if known.configured {
            settings_more_menu(
                self,
                p,
                MoreMenu {
                    page: "media-gen",
                    key: service.id,
                    tooltip: ghostex_i18n::tr_args("More for {name}", &[("name", service.name)])
                        .into(),
                    size: 32.0,
                },
                vec![
                    MenuRow::action_in("Change Key…", move |page: &mut Self, window, cx| {
                        page.open_key_form(service.id, window, cx);
                    }),
                    MenuRow::action("Remove Key…", move |page: &mut Self, cx| {
                        page.form = Some(OpenForm::RemoveKey(service.id));
                        cx.notify();
                    })
                    .destructive(),
                ],
                cx,
            )
        } else if adding {
            div().into_any_element()
        } else {
            settings_button(
                p,
                SharedString::from(format!("media-gen-add-key-{}", service.id)),
                KEY_BUTTONS[usize::from(known.unreadable)],
                None,
                ButtonVariant::Outline,
                self.until_read(cx),
                None,
                move |page: &mut Self, window, cx| page.open_key_form(service.id, window, cx),
                cx,
            )
        };
        let mut row = ServiceRow::new(
            format!("media-gen-key-row-{}", service.id),
            service_mark(p, ICON_KEY),
            name,
            line.clone(),
        )
        .info(info)
        .action(control_to_come(p, unread, action))
        .action_width(
            KEY_BUTTONS
                .into_iter()
                .map(|label| {
                    let word = ghostex_i18n::tr(label);
                    KEY_BUTTON_AROUND
                        + settings_text_width(word, 14.0, gpui::FontWeight::NORMAL, window)
                })
                .fold(0.0, f32::max),
        );
        row = if unread {
            row.line_to_come(words_to_come(p, line, STATUS_DOT, LINE, window))
        } else {
            row.status(status)
        };
        if let Some((picture, video)) = media.prices(service.id) {
            let picture =
                ghostex_i18n::tr_args("About {price} a picture", &[("price", &dollars(picture))]);
            let video =
                ghostex_i18n::tr_args("5 s of video from {price}", &[("price", &dollars(video))]);
            row = if waiting {
                let [first, second] = PRICE_LINES;
                row.price(
                    words_to_come(p, picture, 0.0, first, window),
                    words_to_come(p, video, 0.0, second, window),
                )
            } else {
                row.price(picture, video)
            };
        }
        row.render(p)
    }

    /// Opens the box a key is pasted in, under its service, ready to paste.
    pub(super) fn open_key_form(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(service) = key_service(id) else {
            return;
        };
        let input = cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(
                crate::app::window::native_modal_kit::tr_text(service.placeholder),
            )
        });
        let enter = cx.subscribe_in(
            &input,
            window,
            |page: &mut Self, _, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    page.save_key(cx);
                }
            },
        );
        input.update(cx, |input, cx| input.focus(window, cx));
        self.form = Some(OpenForm::Key(KeyForm {
            service,
            input,
            testing: false,
            error: None,
            _enter: enter,
        }));
        cx.notify();
    }

    fn key_form(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(OpenForm::Key(form)) = &self.form else {
            return div().into_any_element();
        };
        let service = form.service;
        let (input, testing, error) = (form.input.clone(), form.testing, form.error.clone());
        let get = settings_button(
            p,
            "media-gen-get-key",
            "Get a Key",
            Some(ICON_ARROW),
            ButtonVariant::Outline,
            false,
            None,
            |page: &mut Self, _window, cx| {
                if let Some(OpenForm::Key(form)) = &page.form {
                    open_page(&page.store, form.service.key_page, cx);
                }
            },
            cx,
        );
        let cancel = cancel_button(p, testing, cx);
        let save = settings_button(
            p,
            "media-gen-save-key",
            if testing { "Testing…" } else { "Save Key" },
            None,
            ButtonVariant::Primary,
            testing,
            None,
            |page: &mut Self, _window, cx| page.save_key(cx),
            cx,
        );
        card_inset(
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(quiet(
                    p,
                    ghostex_i18n::tr_args(
                        "Make a key on {service}'s website and paste it here. Ghostex tests it for free and keeps it encrypted on {computer}. Agents never see it.",
                        &[("service", service.name), ("computer", &media.keeper())],
                    ),
                ))
                .child(settings_text_input(p, &input, None, false, window, cx))
                .when_some(error, |form, error| form.child(problem(p, error)))
                .child(form_buttons(Some(get), vec![cancel, save])),
        )
    }

    fn save_key(&mut self, cx: &mut Context<Self>) {
        let Some(OpenForm::Key(form)) = self.form.as_mut().filter(|form| !form.busy()) else {
            return;
        };
        let key = form.input.read(cx).value().trim().to_string();
        if key.is_empty() {
            form.error = Some("Paste the key first.".to_string());
            cx.notify();
            return;
        }
        form.testing = true;
        form.error = None;
        cx.notify();
        let service = form.service;
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaGenKey",
            json!({ "provider": service.id, "apiKey": key }),
            SAVE_KEY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    let form = match &mut page.form {
                        Some(OpenForm::Key(form)) if form.service.id == service.id => Some(form),
                        _ => None,
                    };
                    match (result, form) {
                        (Ok(_), form) => {
                            if form.is_some() {
                                page.form = None;
                            }
                            page.acted = true;
                            if let Some(opened) = &mut page.opened {
                                opened.key_notices.retain(|id| *id != service.id);
                            }
                            page.reload(cx);
                        }
                        // The key stays in the box, so a typo can be fixed.
                        (Err(error), Some(form)) => {
                            form.testing = false;
                            form.error = Some(error);
                        }
                        (Err(error), None) => page.toast_error("The key wasn't saved", &error, cx),
                    }
                    cx.notify();
                });
            },
            cx,
        );
    }

    fn remove_key_form(
        &mut self,
        p: &SettingsPalette,
        service: &'static KeyService,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let cancel = cancel_button(p, false, cx);
        let remove = settings_button(
            p,
            "media-gen-remove-key",
            "Remove Key",
            None,
            ButtonVariant::Destructive,
            false,
            None,
            move |page: &mut Self, _window, cx| page.remove_key(service, cx),
            cx,
        );
        card_inset(
            v_flex()
                .w_full()
                .gap(px(10.0))
                .child(quiet(
                    p,
                    ghostex_i18n::tr_args(
                        "Remove the key? Nothing can use {service} until you add one again. The key itself stays valid on {service}'s website.",
                        &[("service", service.name)],
                    ),
                ))
                .child(form_buttons(None, vec![cancel, remove])),
        )
    }

    fn remove_key(&mut self, service: &'static KeyService, cx: &mut Context<Self>) {
        self.form = None;
        cx.notify();
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaGenKey",
            json!({ "provider": service.id, "remove": true }),
            SAVE_KEY_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Err(error) = result {
                        page.toast_error("The key wasn't removed", &error, cx);
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }
}

/// "Cancel" of any form on the page.
pub(super) fn cancel_button(
    p: &SettingsPalette,
    disabled: bool,
    cx: &mut Context<MediaGenTab>,
) -> AnyElement {
    settings_button(
        p,
        "media-gen-form-cancel",
        "Cancel",
        None,
        ButtonVariant::Outline,
        disabled,
        None,
        |page: &mut MediaGenTab, _window, cx| {
            page.form = None;
            cx.notify();
        },
        cx,
    )
}

/// A form's buttons at the right, `first` alone at the left.
pub(super) fn form_buttons(first: Option<AnyElement>, last: Vec<AnyElement>) -> Div {
    h_flex()
        .w_full()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .children(first)
        .child(h_flex().ml_auto().gap(px(8.0)).children(last))
}

pub(super) fn quiet(p: &SettingsPalette, text: String) -> Div {
    div()
        .text_size(px(13.0))
        .line_height(px(18.2))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
}

pub(super) fn problem(p: &SettingsPalette, text: String) -> Div {
    div()
        .text_size(px(13.0))
        .line_height(px(18.2))
        .text_color(hsla(p.destructive))
        .child(crate::app::screenshot_mode::masked_string(
            ghostex_i18n::tr(&text).to_string(),
        ))
}

fn no_surprises(
    p: &SettingsPalette,
    media: &Snapshot,
    waiting: bool,
    window: &Window,
) -> AnyElement {
    let text = ghostex_i18n::tr_args(
        "No surprises: your agents ask you before one costs more than {price}, and before each one after {limit} in a day. You can change both.",
        &[
            ("price", &dollars(media.config.confirm_above_usd)),
            ("limit", &dollars(media.config.daily_cap_usd)),
        ],
    );
    card_inset(
        h_flex()
            .w_full()
            .items_start()
            .gap(px(14.0))
            .child(settings_icon(ICON_SHIELD, 18.0, p.muted).flex_shrink_0())
            .child(div().flex_1().min_w_0().child(if waiting {
                words_to_come(p, text, 0.0, LINE, window)
            } else {
                quiet(p, text).into_any_element()
            })),
    )
}
