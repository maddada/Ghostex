//! Settings > Media Gen (id `mediaGen`): first what needs the user, then the gallery, what pictures,
//! videos and sounds cost, which model makes them, the plans and the paid services behind them, and where
//! it all is kept. Someone who has set nothing up sees what to start with instead.
//!
//! gxserver keeps everything on one computer (server/src/media/main_computer/); this page reads and
//! changes it there through `/api/readMediaGen`, `/api/setMediaGenConfig` and `/api/setMediaGenKey`.
mod cost;
mod kept;
mod models;
mod opened;
mod plan_sign_in;
mod services;
mod snapshot;
#[cfg(all(test, feature = "modal-demo-snapshot"))]
mod tests;

use super::super::super::native_modal_kit::{NoticeAction, NoticeCard, bind_press};
use super::super::computer_title::names_computers;
use super::super::fields::notice::{
    SERVICE_UNREACHABLE, service_unreachable_state, settings_notice_colors,
};
use super::super::fields::{
    ButtonVariant, DropdownState, FieldStates, HasMoreMenu, OpenMenu, SettingsPage, keep_answer,
    last_answer, settings_button, settings_section, static_note, unseen,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::HoldsUnsavedInput;
use super::extensions::cards::page_column_width;
use super::extensions::place::{extension_place, open_place};
use cost::wrapped_row;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Div, Entity, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    px,
};
use gpui_component::input::InputState;
use gpui_component::v_flex;
use opened::Opened;
use plan_sign_in::PlanSignIn;
use serde_json::{Value, json};
use services::{KeyService, key_service};
use snapshot::Snapshot;
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// The page's last answers (fields/steady.rs).
const ANSWERS: &str = "media-gen";
const ICON_ALERT: &str = "modals/settings/alert-triangle.svg";
const ICON_KEY: &str = "modals/settings/key.svg";
const ICON_COMPUTER: &str = "modals/settings/device-desktop.svg";
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// The plans' CLIs are started to ask whether they are signed in.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(45);
const SAVE_TIMEOUT: Duration = Duration::from_secs(20);

pub(crate) fn media_gen_tab_view(
    store: &Entity<SettingsStore>,
    window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|cx| MediaGenTab::new(store.clone(), window, cx))
        .into()
}

pub(crate) struct MediaGenTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    media: Option<Snapshot>,
    read_error: Option<String>,
    /// `media` is this visit's own answer, not what an earlier one knew.
    fresh: bool,
    /// Counts the reads, so an answer that a newer read overtook is dropped.
    reads: u64,
    /// What the page keeps until it is opened again.
    opened: Option<Opened>,
    /// The user set something up on the page, and the answer about it is still to come.
    acted: bool,
    /// The one form open on the page.
    form: Option<OpenForm>,
    sign_in: Option<PlanSignIn>,
    menus: [DropdownState; models::MENU_COUNT],
    /// The key whose ⋯ menu is open.
    more_menu: Option<OpenMenu>,
    /// The width of the models' table at the last frame.
    table_width: Rc<Cell<f32>>,
    was_active: bool,
    preview_applied: bool,
}

enum OpenForm {
    Key(KeyForm),
    /// "Remove the key?", by service.
    RemoveKey(&'static str),
    Folder(FolderForm),
}

impl OpenForm {
    fn busy(&self) -> bool {
        matches!(self, Self::Key(form) if form.testing)
    }
}

struct KeyForm {
    service: &'static KeyService,
    input: Entity<InputState>,
    testing: bool,
    error: Option<String>,
    _enter: Subscription,
}

struct FolderForm {
    input: Entity<InputState>,
    _enter: Subscription,
}

impl SettingsPage for MediaGenTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl HasMoreMenu for MediaGenTab {
    fn open_more_menu(&mut self) -> &mut Option<OpenMenu> {
        &mut self.more_menu
    }
}

impl HoldsUnsavedInput for MediaGenTab {
    /// A key or a folder is being typed.
    fn holds_unsaved_input(&self, cx: &App) -> bool {
        match &self.form {
            Some(OpenForm::Key(form)) => !form.input.read(cx).value().is_empty(),
            Some(OpenForm::Folder(_)) => true,
            Some(OpenForm::RemoveKey(_)) | None => false,
        }
    }
}

impl MediaGenTab {
    fn new(store: Entity<SettingsStore>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |page: &mut Self, store, cx| {
            let active = store.read(cx).active_tab() == SettingsTabId::MediaGen;
            if active && !page.was_active {
                page.opened = None;
                page.fresh = false;
                page.reload(cx);
            }
            page.was_active = active;
            cx.notify();
        })
        .detach();
        // Back from the browser or a terminal: a key, a sign-in or what was spent may be new.
        cx.observe_window_activation(window, |page: &mut Self, window, cx| {
            if window.is_window_active() && page.was_active {
                page.reload(cx);
            }
        })
        .detach();
        let mut page = Self {
            store,
            fields: FieldStates::default(),
            media: last_answer(ANSWERS, None, "media"),
            read_error: None,
            fresh: false,
            reads: 0,
            opened: None,
            acted: false,
            form: None,
            sign_in: None,
            menus: Default::default(),
            more_menu: None,
            table_width: Rc::new(Cell::new(page_column_width(window) - models::CARD_BORDERS)),
            was_active: true,
            preview_applied: false,
        };
        page.reload(cx);
        page
    }

    /// Reads the page, and once more with whether the plans are signed in, which takes their CLIs
    /// some seconds to say.
    fn reload(&mut self, cx: &mut Context<Self>) {
        if !self.store.read(cx).request().gxserver_rpc_available {
            self.read_error = Some(SERVICE_UNREACHABLE.to_string());
            cx.notify();
            return;
        }
        self.reads += 1;
        self.read(self.reads, false, cx);
        self.read(self.reads, true, cx);
    }

    fn read(&mut self, number: u64, check_sign_in: bool, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/readMediaGen",
            json!({ "checkSignIn": check_sign_in }),
            if check_sign_in {
                SIGN_IN_TIMEOUT
            } else {
                READ_TIMEOUT
            },
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    page.received(number, check_sign_in, result, cx)
                });
            },
            cx,
        );
    }

    fn received(
        &mut self,
        number: u64,
        checked_sign_in: bool,
        result: Result<Value, String>,
        cx: &mut Context<Self>,
    ) {
        if number != self.reads {
            return;
        }
        let read = result.and_then(|answer| {
            serde_json::from_value::<Snapshot>(answer).map_err(|error| error.to_string())
        });
        match read {
            Ok(mut media) => {
                if !checked_sign_in {
                    // What the plans said last stays until they are asked again.
                    for service in &mut media.providers {
                        service.signed_in = self
                            .media
                            .as_ref()
                            .and_then(|shown| shown.service(&service.id))
                            .and_then(|shown| shown.signed_in);
                    }
                }
                self.settle_parts(&media, checked_sign_in);
                keep_answer(ANSWERS, None, "media", media.clone());
                self.media = Some(media);
                self.fresh = true;
                self.read_error = None;
            }
            Err(error) if !checked_sign_in => self.read_error = Some(error),
            Err(_) => {}
        }
        cx.notify();
    }

    /// Shows the change right away. What gxserver answers after it stands, also when it said no.
    fn change_config(&mut self, patch: Value, cx: &mut Context<Self>) {
        // An answer that is still on its way is from before this: it would take the change back.
        self.reads += 1;
        if let Some(media) = &mut self.media {
            media.change(&patch);
            if let Some(opened) = &mut self.opened {
                opened.limit_notice &= media.limit_reached();
            }
            cx.notify();
        }
        let this = cx.weak_entity();
        store_gxserver_rpc(
            &self.store.clone(),
            "/api/setMediaGenConfig",
            patch,
            SAVE_TIMEOUT,
            move |result, cx| {
                let _ = this.update(cx, |page, cx| {
                    if let Err(error) = result {
                        page.toast_error("Not saved", &error, cx);
                    }
                    page.reload(cx);
                });
            },
            cx,
        );
    }

    fn toast_error(&self, title: &str, detail: &str, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.toast("error", title, detail, cx));
    }

    /// What needs the user, above everything else: what was known when the page was opened.
    fn notices(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let colors = settings_notice_colors(p);
        let Some(opened) = &self.opened else {
            return Vec::new();
        };
        let mut notices = Vec::new();
        let keys = opened.key_notices.clone();
        if opened.limit_notice {
            let raise = bind_press(cx, |page: &mut Self, window, cx| {
                page.focus_day_limit(window, cx);
            });
            let notice =
                NoticeCard::new("media-gen-limit", ICON_ALERT, "Today's limit is reached")
                    .body("Until midnight your agents ask you before each paid picture, video or sound. Your plans still work.")
                    .action(NoticeAction::primary("Raise the Limit", raise))
                    .render(&colors);
            notices.push((media.limit_reached(), notice));
        }
        for known in keys.into_iter().filter_map(key_service) {
            let paste = bind_press(cx, move |page: &mut Self, window, cx| {
                page.open_key_form(known.id, window, cx);
            });
            let notice = NoticeCard::new(
                format!("media-gen-unreadable-{}", known.id),
                ICON_KEY,
                ghostex_i18n::tr_args("{service} needs its key again", &[("service", known.name)]),
            )
            .body("Ghostex can't read the saved one anymore. Paste it again to go on.")
            .action(NoticeAction::primary("Paste Key…", paste))
            .render(&colors);
            let needed = (media.service(known.id)).is_some_and(|service| service.unreadable);
            notices.push((needed, notice));
        }
        // One that an answer took back leaves its room, so the page under it stays where it is.
        notices
            .into_iter()
            .map(|(needed, notice)| if needed { notice } else { unseen(notice) })
            .collect()
    }

    /// A card of the page. Until the first answer its rows only take their room.
    fn card(
        &self,
        p: &SettingsPalette,
        title: &'static str,
        line: Option<SharedString>,
        rows: Vec<AnyElement>,
    ) -> Option<Div> {
        let rows = if self.media.is_some() {
            rows
        } else {
            rows.into_iter().map(unseen).collect()
        };
        settings_section(p, title, line, None, rows)
    }

    /// The computer with the keys can't be reached: nothing else on the page would work.
    fn away_section(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let name = media
            .media_main
            .as_ref()
            .map(|main| main.name.clone())
            .unwrap_or_default();
        let notice = NoticeCard::new(
            "media-gen-away",
            ICON_COMPUTER,
            ghostex_i18n::tr_args("Can't reach {computer}", &[("computer", &name)]),
        )
        .body("Your keys, models and pictures are on it. Turn it on, or keep them on another computer.")
        .render(&settings_notice_colors(p));
        let picker = self.computer_picker(p, media, window, cx).map(|dropdown| {
            wrapped_row(
                p,
                "Computer",
                "Another computer starts with its own keys and pictures.".into(),
                dropdown,
            )
        });
        v_flex()
            .w_full()
            .gap(px(16.0))
            .child(notice)
            .children(settings_section(
                p,
                "",
                None,
                None,
                picker.into_iter().collect(),
            ))
            .into_any_element()
    }

    /// "Your pictures, videos and sounds", with the button to where they are made and kept.
    fn gallery_row(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        main_button: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (message, place) = extension_place(self, "mediaGen", cx)?;
        let made = match media.made() {
            0 => ghostex_i18n::tr("None yet.").to_string(),
            made => ghostex_i18n::tr_args("{count} so far.", &[("count", &made.to_string())]),
        };
        let open = settings_button(
            p,
            "media-gen-open",
            "Open Media Gen",
            None,
            if main_button {
                ButtonVariant::Primary
            } else {
                ButtonVariant::Outline
            },
            false,
            None,
            move |page: &mut Self, window, cx| open_place(page, message.clone(), window, cx),
            cx,
        );
        Some(wrapped_row(
            p,
            "Your pictures, videos and sounds",
            format!("{made} {}", ghostex_i18n::tr(place)),
            open,
        ))
    }

    fn blocks(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let waiting = self.media.is_none();
        // What the page will look like is only known where something was set up before.
        let likely =
            self.read_error.is_none() && self.store.read(cx).set_up_here(SettingsTabId::MediaGen);
        let media = match self.media.clone() {
            Some(media) => media,
            None if likely => Snapshot::likely(names_computers(self.store.read(cx))),
            None => return vec![PageBlock::plain(self.no_answer(p, cx))],
        };
        if media.paused {
            return vec![PageBlock::section(
                "mediaGenMainComputer",
                self.away_section(p, &media, window, cx),
            )];
        }
        let first_visit = !waiting
            && self
                .opened
                .get_or_insert_with(|| Opened::known(&media))
                .first_visit;
        let mut blocks: Vec<PageBlock> = self
            .notices(p, &media, cx)
            .into_iter()
            .map(|notice| PageBlock {
                margin_top: 12.0,
                ..PageBlock::plain(notice)
            })
            .collect();
        let mut section = |anchor: &str, element: Option<gpui::Div>| {
            blocks.extend(element.map(|element| PageBlock::section(anchor, element)));
        };
        if first_visit {
            let [plans, keys] = self.start_sections(p, &media, window, cx);
            section("mediaGenPlans", plans);
            section("mediaGenProviders", keys);
            let gallery = self.gallery_row(p, &media, false, cx);
            section(
                "mediaGenMainComputer",
                self.kept_section(p, &media, gallery, window, cx),
            );
            return blocks;
        }
        let gallery = self.gallery_row(p, &media, true, cx);
        section(
            "mediaGenOpen",
            self.card(p, "", None, gallery.into_iter().collect()),
        );
        section("mediaGenSpending", self.cost_section(p, &media, window, cx));
        section(
            "mediaGenDefaults",
            self.models_section(p, &media, window, cx),
        );
        section("mediaGenPlans", self.plans_section(p, &media, cx));
        section(
            "mediaGenProviders",
            self.keys_section(p, &media, window, cx),
        );
        section(
            "mediaGenMainComputer",
            self.kept_section(p, &media, None, window, cx),
        );
        // What was known stays. That the service stopped answering is said under it.
        if self.read_error.is_some() {
            if !self.fresh {
                for block in &mut blocks {
                    let shown =
                        std::mem::replace(&mut block.element, gpui::Empty.into_any_element());
                    block.element = only_shown(shown);
                }
            }
            blocks.push(PageBlock {
                margin_top: 12.0,
                ..PageBlock::plain(self.no_answer(p, cx))
            });
        }
        blocks
    }

    fn no_answer(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        if self.read_error.is_some() {
            return service_unreachable_state(
                p,
                "media-gen-unreachable",
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            );
        }
        // No frame: how the page will look isn't known yet, and a card would change its size.
        div()
            .pt(px(12.0))
            .child(static_note(p, "Reading…", false))
            .into_any_element()
    }

    /// The preview binary's states that no answer reaches (bin/native_modal_demo).
    fn apply_preview_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_applied || self.media.is_none() {
            return;
        }
        self.preview_applied = true;
        match self.store.read(cx).request().preview_state.as_deref() {
            Some("media-gen-add-key") => self.open_key_form("gemini", window, cx),
            Some("media-gen-remove-key") => self.form = Some(OpenForm::RemoveKey("openrouter")),
            _ => {}
        }
    }
}

/// What an earlier visit knew, while gxserver doesn't answer: to look at, not to change.
fn only_shown(element: AnyElement) -> AnyElement {
    div()
        .relative()
        .w_full()
        .opacity(0.6)
        .child(element)
        .child(div().absolute().inset_0().occlude())
        .into_any_element()
}

impl Render for MediaGenTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.apply_preview_state(window, cx);
        let p = self.store.read(cx).palette();
        let blocks = self.blocks(&p, window, cx);
        settings_page(&self.store, SettingsTabId::MediaGen, &p, blocks, cx)
    }
}
