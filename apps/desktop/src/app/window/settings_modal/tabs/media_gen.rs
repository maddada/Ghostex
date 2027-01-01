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
    SERVICE_UNREACHABLE, is_service_unreachable, service_unreachable_state, settings_notice_colors,
};
use super::super::fields::word_width::settings_text_width;
use super::super::fields::{
    ButtonVariant, DropdownState, FieldStates, HasMoreMenu, Off, OpenMenu, RoomSide, SettingsPage,
    Wait, keep_answer, last_answer, room_for, say_unread, settings_button,
    settings_list_item_wrapped, settings_section, skeleton, unread_line, unseen, waiting_bar,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::store::{SettingsStore, store_gxserver_rpc};
use super::HoldsUnsavedInput;
use super::agents::model::agents_from_hud;
use super::extensions::cards::page_column_width;
use super::extensions::place::{extension_place, open_place};
use cost::wrapped_row;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Subscription,
    Window, div, px,
};
use gpui_component::input::InputState;
use gpui_component::v_flex;
use opened::Opened;
use plan_sign_in::PlanSignIn;
use serde_json::{Value, json};
use services::{KeyService, key_service};
use snapshot::{Likely, Snapshot};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

/// The page's last answers (fields/steady.rs).
const ANSWERS: &str = "media-gen";
/// How many cards the page had the last time: which of its two pages it was, before the first
/// answer (`SettingsStore::skeleton_rows`).
pub(crate) const CARDS: &str = "mediaGen/cards";
/// The start page's, and the usual page's.
const START_CARDS: usize = 3;
const USUAL_CARDS: usize = 6;
/// How many services had a key: their lines are of other lengths then.
const KEYS: &str = "mediaGen/keys";
/// How many computers' rows "Where everything is kept" had: one, or none.
const COMPUTER_ROW: &str = "mediaGen/computer";
const ICON_ALERT: &str = "modals/settings/alert-triangle.svg";
const ICON_KEY: &str = "modals/settings/key.svg";
const ICON_COMPUTER: &str = "modals/settings/device-desktop.svg";
const READ_TIMEOUT: Duration = Duration::from_secs(15);
/// The plans' CLIs are started to ask whether they are signed in.
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(45);
const SAVE_TIMEOUT: Duration = Duration::from_secs(20);

/// What says how long the page is before anyone opens it. Unlike `/api/readMediaGen` it opens no
/// saved key, which can bring up a Keychain question on a Mac; a gxserver without it refuses it.
pub(crate) const SHAPE_ENDPOINT: &str = "/api/readMediaGenShape";

/// What [`MediaGenTab::likely`] needs of an answer of `/api/readMediaGen` or [`SHAPE_ENDPOINT`], for
/// `remember_rows`: nothing when it says too little.
pub(crate) fn rows_of(answer: &Value) -> Vec<(&'static str, usize)> {
    serde_json::from_value::<Snapshot>(answer.clone())
        .map(|media| parts_of(&media))
        .unwrap_or_default()
}

fn parts_of(media: &Snapshot) -> Vec<(&'static str, usize)> {
    // The computer with the keys can't be reached, so only its picker is known.
    if media.paused {
        return Vec::new();
    }
    let cards = if media.starts_empty() {
        START_CARDS
    } else {
        USUAL_CARDS
    };
    vec![
        (CARDS, cards),
        (KEYS, media.keys()),
        (COMPUTER_ROW, usize::from(media.computers().is_some())),
    ]
}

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
    /// A read is under way (`read_error` may still be the last one's).
    reading: bool,
    /// `media` is this visit's own answer, not what an earlier one knew.
    fresh: bool,
    /// Since when the page waits for its first answer.
    wait: Wait,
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
            reading: false,
            fresh: false,
            wait: Wait::begin(cx),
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
        self.reading = true;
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
        self.reading &= checked_sign_in;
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
                self.remember_parts(&media, cx);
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

    /// Nothing is known of the page yet but what it looked like the last time: what an answer
    /// brings is drawn as a skeleton.
    fn waiting(&self) -> bool {
        self.media.is_none()
    }

    /// The buttons that are there from the first frame, but need the answer to do something.
    fn until_read(&self, cx: &App) -> Off {
        (self.wait).off(!self.waiting(), self.read_error.is_some(), cx)
    }

    /// The page until the first answer: which parts it has, and what gives its skeletons their size.
    fn likely(&self, cx: &App) -> Snapshot {
        let store = self.store.read(cx);
        let plan_on = || {
            agents_from_hud(store.hud())
                .iter()
                .any(|agent| services::is_plan(&agent.agent_id))
        };
        // Where nothing was set up, an agent whose plan makes pictures already fills the page.
        let set_up = store.set_up_here(SettingsTabId::MediaGen);
        let cards = if set_up || plan_on() {
            USUAL_CARDS
        } else {
            START_CARDS
        };
        Snapshot::likely(Likely {
            start: store.skeleton_rows(CARDS, cards) <= START_CARDS,
            keys: store.skeleton_rows(KEYS, usize::from(set_up)),
            other_computers: store.skeleton_rows(COMPUTER_ROW, usize::from(names_computers(store)))
                > 0,
        })
    }

    /// Keeps what [`Self::likely`] needs the next time: only how many there are.
    fn remember_parts(&self, media: &Snapshot, cx: &mut Context<Self>) {
        self.store.update(cx, |store, cx| {
            for (list, rows) in parts_of(media) {
                store.remember_rows(list, rows, cx);
            }
        });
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
        window: &Window,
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
        let line = format!("{made} {}", ghostex_i18n::tr(place));
        let line = if self.waiting() {
            words_to_come(p, line, 0.0, LINE, window)
        } else {
            line.into_any_element()
        };
        Some(settings_list_item_wrapped(
            p,
            ghostex_i18n::tr("Your pictures, videos and sounds").to_string(),
            line,
            Some(open),
        ))
    }

    fn blocks(
        &mut self,
        p: &SettingsPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        let error = self.read_error.clone();
        let unreachable = error.as_deref().is_some_and(is_service_unreachable);
        let media = match self.media.clone() {
            Some(media) => media,
            None if unreachable => return vec![PageBlock::plain(self.no_answer(p, cx))],
            None => self.likely(cx),
        };
        let mut blocks = self.parts(p, &media, window, cx);
        let Some(error) = error else {
            return blocks;
        };
        // What was known stays, to look at only.
        if !self.waiting() && !self.fresh {
            for block in &mut blocks {
                let shown = std::mem::replace(&mut block.element, gpui::Empty.into_any_element());
                block.element = only_shown(shown);
            }
        }
        if unreachable {
            blocks.push(PageBlock {
                margin_top: 12.0,
                ..PageBlock::plain(self.no_answer(p, cx))
            });
        } else {
            let line = unread_line(
                p,
                "media-gen-unread",
                &error,
                self.reading,
                |page: &mut Self, _window, cx| page.reload(cx),
                cx,
            );
            say_unread(line, cx);
        }
        blocks
    }

    /// The page's parts, with skeletons in them until the first answer.
    fn parts(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<PageBlock> {
        if media.paused {
            return vec![PageBlock::section(
                "mediaGenMainComputer",
                self.away_section(p, media, window, cx),
            )];
        }
        let first_visit = if self.waiting() {
            media.first_visit()
        } else {
            self.opened
                .get_or_insert_with(|| Opened::known(media))
                .first_visit
        };
        let mut blocks: Vec<PageBlock> = self
            .notices(p, media, cx)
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
            let [plans, keys] = self.start_sections(p, media, window, cx);
            section("mediaGenPlans", plans);
            section("mediaGenProviders", keys);
            let gallery = self.gallery_row(p, media, false, window, cx);
            section(
                "mediaGenMainComputer",
                self.kept_section(p, media, gallery, window, cx),
            );
            return blocks;
        }
        let gallery = self.gallery_row(p, media, true, window, cx);
        section(
            "mediaGenOpen",
            settings_section(p, "", None, None, gallery.into_iter().collect()),
        );
        section("mediaGenSpending", self.cost_section(p, media, window, cx));
        section(
            "mediaGenDefaults",
            self.models_section(p, media, window, cx),
        );
        section("mediaGenPlans", self.plans_section(p, media, window, cx));
        section("mediaGenProviders", self.keys_section(p, media, window, cx));
        section(
            "mediaGenMainComputer",
            self.kept_section(p, media, None, window, cx),
        );
        blocks
    }

    /// Ghostex's background service isn't there at all.
    fn no_answer(&mut self, p: &SettingsPalette, cx: &mut Context<Self>) -> AnyElement {
        service_unreachable_state(
            p,
            "media-gen-unreachable",
            |page: &mut Self, _window, cx| page.reload(cx),
            cx,
        )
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

/// The size and the height of a row's quiet line.
const LINE: (f32, f32) = (13.0, 18.2);

/// Words that are still to come: a quiet bar as long as `likely`, which starts `after` its place's
/// left end, in the room `likely` takes.
fn words_to_come(
    p: &SettingsPalette,
    likely: String,
    after: f32,
    (size, line_height): (f32, f32),
    window: &Window,
) -> AnyElement {
    let width = after + settings_text_width(&likely, size, FontWeight::NORMAL, window);
    room_for(
        RoomSide::Start,
        Some(waiting_bar(p, width, line_height).into_any_element()),
        vec![
            div()
                .min_w_0()
                .pl(px(after))
                .text_size(px(size))
                .line_height(px(line_height))
                .child(likely)
                .into_any_element(),
        ],
    )
    .into_any_element()
}

/// `control` once it is known, else a skeleton as large as it.
fn control_to_come(p: &SettingsPalette, waiting: bool, control: AnyElement) -> AnyElement {
    if waiting {
        skeleton(p, control).into_any_element()
    } else {
        control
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
