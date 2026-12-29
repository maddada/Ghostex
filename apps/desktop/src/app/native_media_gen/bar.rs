//! What Media Gen's box at the bottom is made of: its text, its small menus' buttons, the picture
//! to start from, and the button with the price; and the title line. `layout.rs` puts them
//! together, `menus.rs` has the menus.

use std::cell::Cell;
use std::rc::Rc;

use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FontWeight, InteractiveElement as _,
    IntoElement as _, ObjectFit, ParentElement as _, Pixels, ScrollHandle, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledImage as _, Window, div, img, px, rgb,
};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_component::{Sizable as _, Size as ComponentSize, h_flex, v_flex};

use super::model::{GalleryItem, GenKind, MediaGenPage, ModelOption};
use crate::app::window::native_modal_kit::{ModalPalette, hsla, modal_icon};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BarMenu {
    Model,
    Source,
    Sound,
    Voice,
    Language,
    Length,
    Options,
}

const MENUS: usize = BarMenu::Options as usize + 1;

/// A picture's shape: its name, what the models are asked for, and how it is drawn.
pub(super) const SHAPES: [(&str, Option<&str>, (f32, f32)); 6] = [
    ("Any shape", None, (12.0, 12.0)),
    ("Square", Some("1:1"), (12.0, 12.0)),
    ("Wide", Some("16:9"), (16.0, 9.0)),
    ("Tall", Some("9:16"), (9.0, 16.0)),
    ("Photo", Some("4:3"), (14.0, 10.5)),
    ("Portrait", Some("3:4"), (10.5, 14.0)),
];

pub(super) type Act = Rc<dyn Fn(&mut MediaGenPage, &mut Window, &mut Context<MediaGenPage>)>;

pub(super) fn act(
    run: impl Fn(&mut MediaGenPage, &mut Window, &mut Context<MediaGenPage>) + 'static,
) -> Act {
    Rc::new(run)
}

pub(super) struct BarState {
    pub(super) text: Entity<TextareaState>,
    pub(super) search: Entity<InputState>,
    pub(super) menu: Option<BarMenu>,
    /// The model menu asks for the model that steps in when the first one fails.
    pub(super) picks_fallback: bool,
    pub(super) anchors: Vec<Rc<Cell<Bounds<Pixels>>>>,
    pub(super) shape: Option<&'static str>,
    pub(super) count: u32,
    /// The gallery's search field is open.
    pub(super) finds: bool,
    pub(super) width: Rc<Cell<f32>>,
    /// The model list, and whether it still has to show the chosen model.
    pub(super) list: ScrollHandle,
    pub(super) finds_chosen: Cell<bool>,
    /// Which of the listed models the arrow keys are on.
    pub(super) key_at: Option<usize>,
    /// What the text field was last set up for.
    set_for: Option<GenKind>,
    /// The pictures to start from.
    pub(super) sources: Vec<GalleryItem>,
}

impl BarState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<MediaGenPage>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 6)
                .placeholder(tr("Describe the picture you want"))
        });
        cx.observe(&text, |_, _, cx| cx.notify()).detach();
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(tr("Search, or type any provider:model"))
        });
        cx.subscribe(
            &search,
            |this: &mut MediaGenPage, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.bar.key_at = None;
                    cx.notify();
                }
            },
        )
        .detach();
        Self {
            text,
            search,
            menu: None,
            picks_fallback: false,
            anchors: (0..MENUS).map(|_| Rc::default()).collect(),
            shape: None,
            count: 1,
            finds: false,
            width: Rc::new(Cell::new(0.0)),
            list: ScrollHandle::new(),
            finds_chosen: Cell::new(false),
            key_at: None,
            set_for: None,
            sources: Vec::new(),
        }
    }
}

/// Typing in the gallery's search looks at once.
pub(super) fn search_as_typed(search: &Entity<InputState>, cx: &mut Context<MediaGenPage>) {
    cx.subscribe(search, |this, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            this.reload(cx);
        }
    })
    .detach();
}

pub(super) fn kind_icon(kind: GenKind) -> &'static str {
    match kind {
        GenKind::Image => "titlebar/photo.svg",
        GenKind::Edit => "titlebar/wand.svg",
        GenKind::Video => "titlebar/movie.svg",
        GenKind::Audio => "titlebar/volume.svg",
    }
}

fn money(usd: f64) -> String {
    let cents = usd * 100.0;
    if (cents - cents.round()).abs() < 1e-6 {
        format!("${usd:.2}")
    } else {
        format!("${usd:.3}")
    }
}

/// "Nano Banana 3 Pro (Google AI Studio)" as its name and where it comes from.
pub(super) fn name_and_source(model: &ModelOption) -> (String, String) {
    match model.label.rsplit_once(" (") {
        Some((name, from)) => (
            name.to_string(),
            from.trim_end_matches(')')
                .trim_end_matches(" worker")
                .to_string(),
        ),
        None => (model.label.clone(), model.provider.clone()),
    }
}

impl MediaGenPage {
    pub(super) fn narrow(&self) -> bool {
        let width = self.bar.width.get();
        width > 0.0 && width < 720.0
    }

    /// The empty box asks for what is made now.
    pub(super) fn sync_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bar.set_for.replace(self.kind) == Some(self.kind) {
            return;
        }
        let words = match self.kind {
            GenKind::Image => tr("Describe the picture you want"),
            GenKind::Edit => tr("Say what to change in the picture"),
            GenKind::Video => tr("Describe the video you want"),
            GenKind::Audio => return,
        };
        self.bar
            .text
            .update(cx, |text, cx| text.set_placeholder(words, window, cx));
    }

    pub(super) fn prompt_text(&self, cx: &App) -> String {
        self.bar.text.read(cx).value().trim().to_string()
    }

    /// Everything that can make what is asked for, the ready ones first.
    pub(super) fn all_models(&self) -> Vec<ModelOption> {
        let kind = self.kind.id();
        self.models
            .iter()
            .filter(|model| {
                model.kinds.iter().any(|it| it == kind)
                    && (self.kind != GenKind::Audio
                        || model
                            .sound
                            .as_ref()
                            .is_some_and(|facts| facts.can_make(self.sound.sound)))
            })
            .cloned()
            .collect()
    }

    pub(super) fn first_spec(&self) -> Option<String> {
        if self.typed_model.is_some() {
            return self.typed_model.clone();
        }
        if self.kind == GenKind::Audio {
            return self.active_sound_model().map(|model| model.spec.clone());
        }
        self.selected_model
            .clone()
            .or_else(|| self.active_default_spec().map(str::to_string))
    }

    pub(super) fn fallback_spec(&self) -> Option<String> {
        match self.kind {
            GenKind::Image => self.default_image_secondary.clone(),
            GenKind::Edit => self.default_edit_secondary.clone(),
            GenKind::Video => self.default_video_secondary.clone(),
            GenKind::Audio => self.default_audio_secondary.clone(),
        }
    }

    pub(super) fn model_of(&self, spec: &str) -> Option<&ModelOption> {
        self.models.iter().find(|model| model.spec == spec)
    }

    pub(super) fn spec_name(&self, spec: &str) -> String {
        self.model_of(spec)
            .map_or_else(|| spec.to_string(), |model| name_and_source(model).0)
    }

    /// What one of it costs, or that a plan has it.
    pub(super) fn price_of(&self, model: &ModelOption, count: u32, cx: &App) -> String {
        if model.included_in_plan {
            return tr("In your plan").to_string();
        }
        if model.price_is_a_guess {
            return tr("Price unknown").to_string();
        }
        match self.kind {
            GenKind::Video => format!(
                "~{}",
                money(model.est_for_video(self.video_duration, self.video_resolution))
            ),
            GenKind::Audio => {
                let price = self.sound_price_text(model, cx).replace("about ", "~");
                match price.strip_suffix(" per 1,000 characters") {
                    Some(price) => tr_args("{price} / 1,000 letters", &[("price", price)]),
                    None => price.replace(" per ", " / "),
                }
            }
            GenKind::Image | GenKind::Edit => match model.est_cost_usd {
                Some(usd) => format!("~{}", money(usd * f64::from(count))),
                None => model.price_label.clone(),
            },
        }
    }

    pub(super) fn makes_pictures(&self) -> bool {
        matches!(self.kind, GenKind::Image | GenKind::Edit)
    }

    pub(super) fn count_now(&self) -> u32 {
        if self.makes_pictures() {
            self.bar.count
        } else {
            1
        }
    }

    /// The price of what would be made now.
    pub(super) fn price_now(&self, cx: &App) -> Option<String> {
        let spec = self.first_spec()?;
        Some(match self.model_of(&spec) {
            Some(model) => self.price_of(model, self.count_now(), cx),
            None => tr("Price unknown").to_string(),
        })
    }

    /// Whether what would be made now takes today's spending past the user's limit. Their own press is
    /// never held to it, so the page says it before.
    ///
    /// CDXC:MediaGen 2026-12-30 DECISION: User, asked whether Media Gen should warn before their own press passes today's spending limit: "Show the line".
    fn passes_today(&self, cx: &App) -> bool {
        let Some(spec) = self.first_spec() else {
            return false;
        };
        let model = self.model_of(&spec);
        if model.is_some_and(|model| model.included_in_plan) {
            return false;
        }
        let known = model.filter(|model| !model.price_is_a_guess);
        let usd = known.and_then(|model| match self.kind {
            GenKind::Video => Some(model.est_for_video(self.video_duration, self.video_resolution)),
            GenKind::Audio => self.sound_usd(model, cx),
            GenKind::Image | GenKind::Edit => model
                .est_cost_usd
                .map(|usd| usd * f64::from(self.count_now())),
        });
        match usd {
            Some(usd) => usd > 0.0 && self.today_spend_usd + usd > self.daily_cap_usd + 1e-6,
            // Not known, but it costs something.
            None => self.today_spend_usd >= self.daily_cap_usd,
        }
    }

    pub(super) fn toggle_menu(
        &mut self,
        menu: BarMenu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let opens = self.bar.menu != Some(menu);
        self.bar.menu = opens.then_some(menu);
        self.bar.picks_fallback = false;
        self.bar.key_at = None;
        if opens && menu == BarMenu::Source {
            self.load_sources(cx);
        }
        if opens && menu == BarMenu::Model {
            self.bar.finds_chosen.set(true);
            // A list can only scroll once it has been drawn, so the first opening draws twice.
            cx.on_next_frame(window, |_, window, cx| {
                cx.on_next_frame(window, |_, _, cx| cx.notify());
            });
            self.bar.search.update(cx, |search, cx| {
                search.set_value("", window, cx);
                search.focus(window, cx);
            });
        }
        cx.notify();
    }

    pub(super) fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.bar.menu = None;
        self.bar.picks_fallback = false;
        cx.notify();
    }

    /// Remembers where a button was painted, for the menu that hangs on it.
    pub(super) fn anchor(&self, menu: BarMenu) -> AnyElement {
        let cell = self.bar.anchors[menu as usize].clone();
        gpui::canvas(move |bounds, _, _| cell.set(bounds), |_, _, _, _| {})
            .absolute()
            .inset(px(0.0))
            .into_any_element()
    }

    /// A small menu's button inside the box, as the chat's model button.
    pub(super) fn box_button(
        &self,
        p: &ModalPalette,
        menu: BarMenu,
        icon: Option<AnyElement>,
        label: impl Into<SharedString>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = label.into();
        let open = self.bar.menu == Some(menu);
        let hover = hsla(p.raised_hover);
        h_flex()
            .id(SharedString::from(format!("mg-{menu:?}")))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .relative()
            .flex_none()
            .h(px(28.0))
            .px(px(8.0))
            .gap(px(6.0))
            .rounded_full()
            .cursor_pointer()
            .when(open, |el| el.bg(hover))
            .hover(move |style| style.bg(hover))
            .on_click(cx.listener(move |this, _, window, cx| this.toggle_menu(menu, window, cx)))
            .children(icon)
            .child(
                div()
                    .max_w(px(210.0))
                    .truncate()
                    .text_size(px(13.0))
                    .text_color(hsla(p.foreground))
                    .child(label),
            )
            .child(modal_icon("titlebar/chevron-down.svg", 12.0, p.muted))
            .child(self.anchor(menu))
            .into_any_element()
    }

    pub(super) fn icon_button(
        &self,
        p: &ModalPalette,
        id: &'static str,
        words: &'static str,
        icon: &'static str,
        run: Act,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hover = hsla(p.raised_hover);
        div()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(words)
            .flex_none()
            .size(px(28.0))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .tooltip(move |window, cx| {
                crate::app::screenshot_mode::tooltip(words).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
            .child(modal_icon(icon, 16.0, p.muted))
            .into_any_element()
    }

    /// The text of what is asked for, without a frame of its own.
    pub(super) fn text_field(&self, p: &ModalPalette) -> AnyElement {
        let state = if self.kind == GenKind::Audio {
            &self.sound.text
        } else {
            &self.bar.text
        };
        Textarea::new(state)
            .appearance(false)
            .bordered(false)
            .focus_bordered(false)
            .placeholder_color(hsla(p.muted))
            .caret_color(hsla(p.foreground))
            .p_0()
            .text_size(px(14.0))
            .line_height(px(21.0))
            .text_color(hsla(p.foreground))
            .into_any_element()
    }

    /// Makes it, with its price in it. Without a model it asks for one.
    pub(super) fn go_button(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let price = self.price_now(cx);
        let locked = (self.kind == GenKind::Audio && !self.sound_ready)
            || self.pause_message.is_some()
            || self.generating;
        let written = if self.kind == GenKind::Audio {
            !self.sound.text.read(cx).value().trim().is_empty()
        } else {
            !self.prompt_text(cx).is_empty()
        };
        let what = match (self.kind, self.count_now()) {
            (GenKind::Image, 1) => tr("Make the picture"),
            (GenKind::Image, _) => tr("Make the pictures"),
            (GenKind::Edit, _) => tr("Edit the picture"),
            (GenKind::Video, _) => tr("Make the video"),
            (GenKind::Audio, _) => tr("Make the sound"),
        };
        let words = match &price {
            _ if self.generating => tr("Making it...").to_string(),
            None => tr("Choose a model").to_string(),
            Some(price) => price.clone(),
        };
        let asks_model = price.is_none();
        let (fill, ink) = if p.light {
            (rgb(0x7db8fb), rgb(0xffffff))
        } else {
            (rgb(0xe5e5e5), rgb(0x171717))
        };
        h_flex()
            .id("mg-go")
            .role(gpui::Role::Button)
            .aria_label(format!("{what}, {words}"))
            .flex_none()
            .h(px(30.0))
            .pl(px(12.0))
            .pr(px(8.0))
            .rounded_full()
            .gap(px(6.0))
            .bg(fill)
            .text_size(px(13.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(ink)
            .whitespace_nowrap()
            .when(locked || (!written && !asks_model), |el| el.opacity(0.5))
            .when(!locked, |el| {
                el.cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if asks_model {
                            this.toggle_menu(BarMenu::Model, window, cx);
                        } else {
                            this.bar.menu = None;
                            this.generate_now(cx);
                        }
                    }))
            })
            .child(words)
            .child(
                gpui::svg()
                    .path("titlebar/arrow-up.svg")
                    .size(px(16.0))
                    .text_color(ink),
            )
            .into_any_element()
    }

    /// The picture an edit starts from (needed) or a video starts with (if wanted).
    pub(super) fn source_tile(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let path = self.ref_image_input.read(cx).value().trim().to_string();
        let item = self
            .items
            .iter()
            .chain(&self.bar.sources)
            .find(|item| !path.is_empty() && item.file_path.as_deref() == Some(path.as_str()));
        let thumb = item.and_then(|item| self.thumbs.get(&item.id).cloned());
        let hover = hsla(p.raised_hover);
        let (title, note) = if path.is_empty() {
            if self.kind == GenKind::Edit {
                (
                    tr("Choose the picture to change"),
                    tr("From your gallery or a file"),
                )
            } else {
                (tr("Start from a picture"), tr("Only if you want"))
            }
        } else {
            (tr("Picture to start from"), "")
        };
        let name = item.map_or_else(
            || path.rsplit(['/', '\\']).next().unwrap_or("").to_string(),
            |item| item.prompt.clone(),
        );
        let filled = !path.is_empty();
        h_flex()
            .w_full()
            .child(
                h_flex()
                    .id("mg-source")
                    .role(gpui::Role::Button)
                    .aria_label(title)
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .gap(px(10.0))
                    .p(px(6.0))
                    .pr(px(12.0))
                    .rounded(px(8.0))
                    .border_1()
                    .when(!filled, |el| el.border_dashed())
                    .border_color(hsla(p.hairline))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hover))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.toggle_menu(BarMenu::Source, window, cx)
                    }))
                    .child(
                        div()
                            .flex_none()
                            .size(px(40.0))
                            .rounded(px(6.0))
                            .overflow_hidden()
                            .bg(hsla(p.raised))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(match thumb {
                                Some(image) => img(image)
                                    .size_full()
                                    .object_fit(ObjectFit::Cover)
                                    .into_any_element(),
                                None => modal_icon(
                                    if filled {
                                        "titlebar/photo.svg"
                                    } else {
                                        "titlebar/plus.svg"
                                    },
                                    16.0,
                                    p.muted,
                                )
                                .into_any_element(),
                            }),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(hsla(p.foreground))
                                    .child(title),
                            )
                            .child(
                                div()
                                    .max_w(px(260.0))
                                    .truncate()
                                    .text_size(px(11.5))
                                    .text_color(hsla(p.muted))
                                    .child(if filled { name } else { note.to_string() }),
                            ),
                    )
                    .child(self.anchor(BarMenu::Source)),
            )
            .when(filled, |el| {
                el.child(self.icon_button(
                    p,
                    "mg-source-off",
                    tr("Take the picture out"),
                    "titlebar/x.svg",
                    act(|this, window, cx| this.set_source("", window, cx)),
                    cx,
                ))
            })
            .into_any_element()
    }

    pub(super) fn set_source(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let path = path.to_string();
        self.ref_image_input
            .update(cx, |input, cx| input.set_value(path, window, cx));
        self.bar.menu = None;
        cx.notify();
    }

    /// Buttons of which one is on, side by side.
    pub(super) fn segments(
        &self,
        p: &ModalPalette,
        id: &'static str,
        fill_row: bool,
        items: Vec<(&'static str, bool, Act)>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = h_flex()
            .p(px(2.0))
            .gap(px(2.0))
            .rounded(px(8.0))
            .bg(hsla(p.raised));
        row = if fill_row {
            row.w_full()
        } else {
            row.flex_none()
        };
        for (index, (label, on, run)) in items.into_iter().enumerate() {
            let hover = hsla(p.raised_hover);
            row = row.child(
                h_flex()
                    .id((id, index))
                    .role(gpui::Role::RadioButton)
                    .aria_label(label)
                    .when(fill_row, |el| el.flex_1())
                    .justify_center()
                    .h(px(28.0))
                    .px(px(8.0))
                    .gap(px(6.0))
                    .rounded(px(6.0))
                    .text_size(px(12.5))
                    .whitespace_nowrap()
                    .text_color(hsla(if on { p.foreground } else { p.muted }))
                    .when(on, |el| el.bg(hover).font_weight(FontWeight::MEDIUM))
                    .when(!on, |el| {
                        el.cursor_pointer()
                            .hover(move |style| style.bg(hover.opacity(0.5)))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
                    .child(label),
            );
        }
        row.into_any_element()
    }

    pub(super) fn shape_mark(&self, p: &ModalPalette, shape: usize, on: bool) -> AnyElement {
        let (_, ratio, (width, height)) = SHAPES[shape];
        div()
            .flex_none()
            .size(px(16.0))
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(width))
                    .h(px(height))
                    .rounded(px(2.0))
                    .border_1()
                    .when(ratio.is_none(), |el| el.border_dashed())
                    .border_color(hsla(if on { p.foreground } else { p.muted })),
            )
            .into_any_element()
    }

    pub(super) fn picked_shape(&self) -> usize {
        SHAPES
            .iter()
            .position(|(_, ratio, _)| *ratio == self.bar.shape)
            .unwrap_or(0)
    }

    /// What went wrong, what waits, and the question about a price above the limits.
    pub(super) fn bar_notes(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes = Vec::new();
        let mut question = None;
        if self.kind == GenKind::Audio {
            if !self.sound_ready {
                notes.push(
                    div()
                        .text_size(px(12.5))
                        .text_color(hsla(p.destructive))
                        .child(ghostex_i18n::tr_args(
                            "{computer} keeps your keys and runs an older Ghostex without sound. Update it, then try again.",
                            &[("computer", &self.main_name)],
                        ))
                        .into_any_element(),
                );
            }
            question = self.render_price_question(p, cx);
        }
        // The question says it too.
        if question.is_none() && !self.generating && self.passes_today(cx) {
            let limit = format!("${:.2}", self.daily_cap_usd);
            notes.push(
                div()
                    .px(px(4.0))
                    .text_size(px(12.5))
                    .text_color(hsla(p.destructive))
                    .child(tr_args(
                        "This goes past today's limit of {limit}.",
                        &[("limit", &limit)],
                    ))
                    .into_any_element(),
            );
        }
        notes.extend(question);
        if let Some((ok, words)) = self.banner.clone() {
            notes.push(
                div()
                    .px(px(4.0))
                    .text_size(px(12.5))
                    .text_color(hsla(if ok { p.muted } else { p.destructive }))
                    .child(words)
                    .into_any_element(),
            );
        }
        notes
    }

    /// The title line: where it runs, what today cost, and the way to the keys.
    pub(super) fn page_header(
        &self,
        p: &ModalPalette,
        middle: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let part = if self.daily_cap_usd > 0.0 {
            (self.today_spend_usd / self.daily_cap_usd).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let tone = if part >= 0.9 { p.destructive } else { p.muted };
        let hover = hsla(p.raised_hover);
        let narrow = self.narrow();
        h_flex()
            .w_full()
            .flex_none()
            .h(px(52.0))
            .px(px(20.0))
            .gap(px(10.0))
            .justify_between()
            .child(
                h_flex()
                    .min_w_0()
                    .gap(px(8.0))
                    .child(modal_icon("titlebar/photo.svg", 18.0, p.foreground))
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child("Media Gen"),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(tr_args("on {computer}", &[("computer", &self.main_name)])),
                    ),
            )
            .children(middle)
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(4.0))
                    .child(
                        h_flex()
                            .id("mg-spend")
                            .role(gpui::Role::Button)
                            .aria_label(tr("Today's spending limit"))
                            .h(px(28.0))
                            .px(px(8.0))
                            .gap(px(8.0))
                            .rounded_full()
                            .cursor_pointer()
                            .hover(move |style| style.bg(hover))
                            .tooltip(|window, cx| {
                                crate::app::screenshot_mode::tooltip(tr(
                                    "What Media Gen spent today and your limit. Click to change it.",
                                ))
                                .build(window, cx)
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.open_media_settings(cx)))
                            .when(!narrow, |el| {
                                el.child(
                                    div()
                                        .w(px(48.0))
                                        .h(px(4.0))
                                        .rounded_full()
                                        .bg(hsla(p.raised_hover))
                                        .child(
                                            div()
                                                .h_full()
                                                .w(gpui::relative(part))
                                                .rounded_full()
                                                .bg(hsla(tone)),
                                        ),
                                )
                            })
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(hsla(tone))
                                    .whitespace_nowrap()
                                    .child({
                                        let spent = format!("${:.2}", self.today_spend_usd);
                                        let limit = format!("${:.2}", self.daily_cap_usd);
                                        let spent = [("spent", &*spent), ("limit", &*limit)];
                                        if narrow {
                                            tr_args("{spent} of {limit}", &spent)
                                        } else {
                                            tr_args("{spent} of {limit} today", &spent)
                                        }
                                    }),
                            ),
                    )
                    .child(self.icon_button(
                        p,
                        "mg-refresh",
                        tr("Refresh"),
                        "titlebar/refresh.svg",
                        act(|this, _, cx| this.reload(cx)),
                        cx,
                    ))
                    .child(self.icon_button(
                        p,
                        "mg-settings",
                        tr("Providers, keys and limits"),
                        "titlebar/settings.svg",
                        act(|this, _, cx| this.open_media_settings(cx)),
                        cx,
                    )),
            )
            .into_any_element()
    }

    pub(super) fn gallery_search(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        if !self.bar.finds {
            return self.icon_button(
                p,
                "mg-find",
                tr("Search your gallery"),
                "titlebar/search.svg",
                act(|this, window, cx| {
                    this.bar.finds = true;
                    this.search_input
                        .update(cx, |search, cx| search.focus(window, cx));
                    cx.notify();
                }),
                cx,
            );
        }
        h_flex()
            .w(px(230.0))
            .h(px(30.0))
            .pl(px(10.0))
            .pr(px(2.0))
            .gap(px(6.0))
            .rounded_full()
            .border_1()
            .border_color(hsla(p.hairline))
            .child(modal_icon("titlebar/search.svg", 13.0, p.muted))
            .child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.search_input)
                        .with_size(ComponentSize::Small)
                        .appearance(false)
                        .bordered(false)
                        .focus_bordered(false)
                        .px(px(0.0)),
                ),
            )
            .child(self.icon_button(
                p,
                "mg-find-off",
                tr("Close the search"),
                "titlebar/x.svg",
                act(|this, window, cx| {
                    this.bar.finds = false;
                    this.search_input
                        .update(cx, |search, cx| search.set_value("", window, cx));
                    this.reload(cx);
                }),
                cx,
            ))
            .into_any_element()
    }
}
