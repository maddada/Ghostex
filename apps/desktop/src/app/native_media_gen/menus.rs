//! The small menus of Media Gen's box. They look like the chat's model picker (12px rows on a 10px
//! card, `native_chat/option_menu/model_menu/style.rs`) and hang on the button that opened them.

use ghostex_i18n::{tr, tr_args};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnchoredPositionMode, AnyElement, App, Context, InteractiveElement as _, IntoElement as _,
    MouseDownEvent, ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window, anchored, deferred, div, img, point, px,
};
use gpui_component::input::Input;
use gpui_component::{Sizable as _, Size as ComponentSize, h_flex, v_flex};
use serde_json::json;

use super::bar::{Act, BarMenu, SHAPES, act, kind_icon, name_and_source};
use super::model::{GalleryFilter, GenKind, MediaGenPage, ModelOption};
use crate::app::gx_store::gx_rpc;
use crate::app::window::native_modal_kit::{
    ModalPalette, UI_RADIUS_PANEL, UI_RADIUS_SMALL, hsla, modal_icon,
};

impl MediaGenPage {
    pub(super) fn open_menu(
        &self,
        p: &ModalPalette,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let menu = self.bar.menu?;
        let trigger = self.bar.anchors[menu as usize].get();
        let view = window.viewport_size();
        let (width, card) = match menu {
            BarMenu::Kind => (185.0, self.kind_menu(p, cx)),
            BarMenu::Model => {
                let wide = if self.kind == GenKind::Audio {
                    490.0_f32
                } else {
                    440.0
                };
                let width = wide.min(view.width.as_f32() - 16.0);
                (width, self.model_menu(p, width, cx))
            }
            BarMenu::Source => (300.0, self.source_menu(p, cx)),
            BarMenu::Sound => (190.0, self.sound_menu(p, cx)),
            BarMenu::Voice => (250.0, self.voice_menu(p, cx)),
            BarMenu::Language => (210.0, self.language_menu(p, cx)),
            BarMenu::Length => (200.0, self.length_menu(p, cx)),
            BarMenu::Options => (270.0, self.options_menu(p, cx)),
        };
        let below = trigger.origin.y + trigger.size.height + px(6.0);
        let room = view.height - below;
        let upward = room < px(380.0) && trigger.origin.y > room;
        let at = if upward {
            point(trigger.origin.x, trigger.origin.y - px(6.0))
        } else {
            point(trigger.origin.x, below)
        };
        let most = (if upward { trigger.origin.y } else { room }) - px(16.0);
        let card = v_flex()
            .id("mg-menu")
            .occlude()
            .w(px(width))
            .max_h(most.min(px(470.0)))
            .rounded(px(UI_RADIUS_PANEL))
            .border_1()
            .border_color(hsla(p.menu_border))
            .bg(hsla(p.menu_background).alpha(1.0))
            .shadow_lg()
            .overflow_hidden()
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if !trigger.contains(&event.position) {
                    this.close_menu(cx);
                }
            }))
            .child(card);
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Window)
                    .position(at)
                    .anchor(if upward {
                        gpui::Anchor::BottomLeft
                    } else {
                        gpui::Anchor::TopLeft
                    })
                    .snap_to_window_with_margin(px(8.0))
                    .child(card),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }

    fn rows(&self, id: &'static str, rows: Vec<AnyElement>) -> AnyElement {
        v_flex()
            .id(id)
            .p(px(4.0))
            .gap(px(1.0))
            .min_h_0()
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn row(
        &self,
        p: &ModalPalette,
        id: impl Into<SharedString>,
        icon: Option<AnyElement>,
        label: impl Into<SharedString>,
        note: Option<String>,
        on: bool,
        run: Act,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let label: SharedString = label.into();
        let hover = hsla(p.raised_hover);
        h_flex()
            .id(id.into())
            .role(gpui::Role::MenuItemRadio)
            .aria_label(label.clone())
            .flex_none()
            .h(px(32.0))
            .px(px(8.0))
            .gap(px(8.0))
            .rounded(px(UI_RADIUS_SMALL))
            .cursor_pointer()
            .text_size(px(13.0))
            .text_color(hsla(p.foreground))
            .hover(move |style| style.bg(hover))
            .when(on, |el| el.bg(hsla(p.menu_selected_background())))
            .on_click(cx.listener(move |this, _, window, cx| run(this, window, cx)))
            .children(icon)
            .child(div().flex_1().min_w_0().truncate().child(label))
            .children(note.map(|note| {
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(note)
            }))
            .when(on, |el| {
                el.child(modal_icon("titlebar/check.svg", 14.0, p.foreground))
            })
            .into_any_element()
    }

    fn heading(&self, p: &ModalPalette, words: impl Into<SharedString>) -> AnyElement {
        div()
            .flex_none()
            .px(px(8.0))
            .pt(px(8.0))
            .pb(px(3.0))
            .text_size(px(11.5))
            .text_color(hsla(p.muted))
            .child(words.into())
            .into_any_element()
    }

    /// What the model menu lists: a typed provider:model that Ghostex doesn't know, then the models
    /// that fit the search, in their groups. The last group needs a key first.
    fn listed_models(&self, cx: &App) -> (Option<String>, [Vec<ModelOption>; 3]) {
        let typed = self.bar.search.read(cx).value().trim().to_string();
        let wanted = typed.to_lowercase();
        let first = self.first_spec();
        let models = self.all_models().into_iter().filter(|model| {
            (model.label.to_lowercase().contains(&wanted)
                || model.spec.to_lowercase().contains(&wanted))
                && (!self.bar.picks_fallback || Some(&model.spec) != first.as_ref())
        });
        let cost = |model: &ModelOption| {
            model
                .est_cost_usd
                .or(model.est_cost_per_sec_usd)
                .filter(|_| !model.price_is_a_guess)
                .unwrap_or(f64::MAX)
        };
        let (ready, locked): (Vec<_>, Vec<_>) = models.partition(|model| model.ready);
        let (plan, mut paid): (Vec<_>, Vec<_>) =
            ready.into_iter().partition(|model| model.included_in_plan);
        paid.sort_by(|a, b| cost(a).total_cmp(&cost(b)));
        let whole = typed
            .split_once(':')
            .is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty());
        let is_new = whole && self.model_of(&typed).is_none();
        (is_new.then_some(typed), [plan, paid, locked])
    }

    /// The listed model Enter picks: the one the arrows are on, else what a search found first.
    fn model_at(&self, cx: &App) -> Option<usize> {
        let searched = !self.bar.search.read(cx).value().trim().is_empty();
        self.bar.key_at.or(searched.then_some(0))
    }

    /// Up and Down move through the listed models and stop at both ends, Enter picks, as in the
    /// chat's model picker.
    pub(super) fn model_menu_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        if self.bar.menu != Some(BarMenu::Model) || !matches!(key, "up" | "down" | "enter") {
            return false;
        }
        let (typed, [plan, paid, locked]) = self.listed_models(cx);
        let stops: Vec<(String, bool)> = typed
            .into_iter()
            .map(|spec| (spec, true))
            .chain(plan.into_iter().chain(paid).map(|model| (model.spec, true)))
            .chain(locked.into_iter().map(|model| (model.spec, false)))
            .collect();
        if key == "enter" {
            if let Some((spec, usable)) = self.model_at(cx).and_then(|at| stops.get(at)).cloned() {
                self.press_model(spec, usable, cx);
            }
            return true;
        }
        let on = if self.bar.picks_fallback {
            self.fallback_spec()
        } else {
            self.first_spec()
        };
        let from = self
            .model_at(cx)
            .or_else(|| stops.iter().position(|(spec, _)| Some(spec) == on.as_ref()));
        self.bar.key_at = match (from, key) {
            (None, _) => (!stops.is_empty()).then_some(0),
            (Some(at), "up") => Some(at.saturating_sub(1)),
            (Some(at), _) => Some((at + 1).min(stops.len().saturating_sub(1))),
        };
        self.bar.finds_chosen.set(true);
        cx.notify();
        true
    }

    fn press_model(&mut self, spec: String, usable: bool, cx: &mut Context<Self>) {
        if usable {
            self.choose_model(spec, cx);
        } else {
            self.close_menu(cx);
            self.open_media_settings(cx);
        }
    }

    /// Name, where it comes from and price in columns; the search field takes any provider:model.
    fn model_menu(&self, p: &ModalPalette, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let picks_fallback = self.bar.picks_fallback;
        let count = self.count_now();
        let first = self.first_spec();
        let fallback = self.fallback_spec();
        let on = if picks_fallback {
            fallback.clone()
        } else {
            first.clone()
        };
        let (typed, groups) = self.listed_models(cx);
        let source_width = if width < 400.0 { 96.0 } else { 118.0 };
        let price_width = if self.kind == GenKind::Audio {
            122.0
        } else {
            72.0
        };
        let at = self.model_at(cx);
        let mut shown_row = None;
        let mut rows = Vec::new();
        let mut stop = 0;
        if let Some(spec) = typed {
            let words = tr_args("Use {model}", &[("model", &spec)]);
            rows.push(self.row(
                p,
                "mg-model-typed",
                Some(modal_icon("titlebar/plus.svg", 14.0, p.muted).into_any_element()),
                words,
                Some(tr("Price unknown").to_string()),
                at == Some(0),
                act(move |this, _, cx| this.choose_model(spec.clone(), cx)),
                cx,
            ));
            stop = 1;
        }
        let [plan, paid, locked] = groups;
        for (title, group, usable) in [
            (tr("In your plan"), plan, true),
            (tr("Paid each time"), paid, true),
            (tr("Need a key first"), locked, false),
        ] {
            if group.is_empty() {
                continue;
            }
            rows.push(self.heading(p, title));
            for model in group {
                let (name, source) = name_and_source(&model);
                let price = if model.included_in_plan {
                    String::new()
                } else {
                    self.price_of(&model, count, cx)
                };
                let chosen = on.as_ref() == Some(&model.spec);
                let spec = model.spec.clone();
                let hover = hsla(p.raised_hover);
                let lit = at.map_or(chosen, |at| at == stop);
                stop += 1;
                if lit {
                    shown_row = Some(rows.len());
                }
                rows.push(
                    h_flex()
                        .id(SharedString::from(format!("mg-model-{spec}")))
                        .role(gpui::Role::MenuItemRadio)
                        .aria_label(format!("{name}, {source}, {price}"))
                        .flex_none()
                        .h(px(32.0))
                        .px(px(8.0))
                        .gap(px(8.0))
                        .rounded(px(UI_RADIUS_SMALL))
                        .cursor_pointer()
                        .text_size(px(13.0))
                        .hover(move |style| style.bg(hover))
                        .when(lit, |el| el.bg(hsla(p.menu_selected_background())))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.press_model(spec.clone(), usable, cx)
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(hsla(if usable { p.foreground } else { p.muted }))
                                .child(name),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(source_width))
                                .truncate()
                                .text_size(px(12.0))
                                .text_color(hsla(p.muted))
                                .child(source),
                        )
                        .child(
                            div()
                                .flex_none()
                                .w(px(price_width))
                                .truncate()
                                .text_right()
                                .text_size(px(12.0))
                                .text_color(hsla(if usable { p.foreground } else { p.muted }))
                                .child(if usable {
                                    price
                                } else {
                                    tr("Add key").to_string()
                                }),
                        )
                        .child(div().flex_none().w(px(14.0)).when(chosen, |el| {
                            el.child(modal_icon("titlebar/check.svg", 14.0, p.foreground))
                        }))
                        .into_any_element(),
                );
            }
        }
        if rows.is_empty() {
            rows.push(self.heading(
                p,
                tr("No model by that name. Type it as provider:model to use it."),
            ));
        }

        if self.bar.list.bounds().size.height > px(0.0)
            && self.bar.finds_chosen.replace(false)
            && let Some(row) = shown_row
        {
            self.bar.list.scroll_to_item(row);
        }
        v_flex()
            .min_h_0()
            .child(
                h_flex()
                    .flex_none()
                    .h(px(36.0))
                    .px(px(12.0))
                    .gap(px(8.0))
                    .border_b_1()
                    .border_color(hsla(p.hairline))
                    .child(modal_icon("titlebar/search.svg", 13.0, p.muted))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.bar.search)
                                .with_size(ComponentSize::Small)
                                .appearance(false)
                                .bordered(false)
                                .focus_bordered(false)
                                .px(px(0.0))
                                .text_size(px(13.0)),
                        ),
                    ),
            )
            .when(picks_fallback, |el| {
                el.child(
                    div()
                        .flex_none()
                        .px(px(12.0))
                        .pt(px(8.0))
                        .text_size(px(12.0))
                        .text_color(hsla(p.foreground))
                        .child(tr("Which one makes it when the first model can't?")),
                )
            })
            .child(
                v_flex()
                    .id("mg-models")
                    .p(px(4.0))
                    .gap(px(1.0))
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.bar.list)
                    .children(rows),
            )
            .child(self.model_menu_end(p, first, fallback, cx))
            .into_any_element()
    }

    /// The menu's last lines: the model that steps in, and which one is used from now on.
    fn model_menu_end(
        &self,
        p: &ModalPalette,
        first: Option<String>,
        fallback: Option<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut end = v_flex()
            .flex_none()
            .p(px(4.0))
            .border_t_1()
            .border_color(hsla(p.hairline));
        if self.bar.picks_fallback {
            return end
                .child(self.row(
                    p,
                    "mg-fallback-none",
                    None,
                    tr("No second model"),
                    None,
                    fallback.is_none(),
                    act(|this, _, cx| this.save_fallback(None, cx)),
                    cx,
                ))
                .into_any_element();
        }
        let is_default = first.as_deref() == self.active_default_spec();
        if let Some(first) = first.filter(|_| !is_default) {
            let name = self.spec_name(&first);
            end = end.child(self.row(
                p,
                "mg-default",
                Some(modal_icon("titlebar/pin-outline.svg", 14.0, p.muted).into_any_element()),
                tr_args("Always start with {model}", &[("model", &name)]),
                None,
                false,
                act(move |this, _, cx| this.save_default(first.clone(), cx)),
                cx,
            ));
        }
        let name = fallback.map_or_else(|| tr("None").to_string(), |spec| self.spec_name(&spec));
        end.child(self.row(
            p,
            "mg-fallback",
            Some(modal_icon("titlebar/corner-down-right.svg", 14.0, p.muted).into_any_element()),
            tr("If it fails"),
            Some(format!("{name}  ·  {}", tr("Change"))),
            false,
            act(|this, _, cx| {
                this.bar.picks_fallback = true;
                this.bar.key_at = None;
                cx.notify();
            }),
            cx,
        ))
        .into_any_element()
    }

    fn choose_model(&mut self, spec: String, cx: &mut Context<Self>) {
        if self.bar.picks_fallback {
            return self.save_fallback(Some(spec), cx);
        }
        let known = self.model_of(&spec).is_some();
        (self.selected_model, self.typed_model) = if known {
            (Some(spec), None)
        } else {
            (None, Some(spec))
        };
        if !self.generating {
            self.banner = None;
        }
        self.close_menu(cx);
    }

    fn save_fallback(&mut self, spec: Option<String>, cx: &mut Context<Self>) {
        let kind = self.kind;
        match kind {
            GenKind::Image => self.default_image_secondary = spec.clone(),
            GenKind::Edit => self.default_edit_secondary = spec.clone(),
            GenKind::Video => self.default_video_secondary = spec.clone(),
            GenKind::Audio => self.default_audio_secondary = spec.clone(),
        }
        self.bar.picks_fallback = false;
        cx.notify();
        self.save_choice(json!({ "kind": kind.id(), "secondary": spec }), cx);
    }

    fn save_default(&mut self, spec: String, cx: &mut Context<Self>) {
        let kind = self.kind;
        match kind {
            GenKind::Image => self.default_image_primary = Some(spec.clone()),
            GenKind::Edit => self.default_edit_primary = Some(spec.clone()),
            GenKind::Video => self.default_video_primary = Some(spec.clone()),
            GenKind::Audio => self.default_audio_primary = Some(spec.clone()),
        }
        cx.notify();
        self.save_choice(json!({ "kind": kind.id(), "primary": spec }), cx);
    }

    fn save_choice(&self, change: serde_json::Value, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            if let Err(error) = gx_rpc(None, "/api/setMediaGenConfig", change).await {
                let _ = this.update(cx, |page, cx| {
                    page.banner = Some((false, error.to_string()));
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn kind_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let kinds = [
            GenKind::Image,
            GenKind::Edit,
            GenKind::Video,
            GenKind::Audio,
        ];
        let rows = kinds
            .into_iter()
            .map(|kind| {
                self.row(
                    p,
                    format!("mg-kind-{}", kind.id()),
                    Some(modal_icon(kind_icon(kind), 14.0, p.muted).into_any_element()),
                    kind.label(),
                    None,
                    self.kind == kind,
                    act(move |this, _, cx| {
                        if this.kind != kind {
                            this.set_kind(kind, cx);
                        }
                        if this.filter != GalleryFilter::All {
                            this.set_filter(kind.filter(), cx);
                        }
                        this.close_menu(cx);
                    }),
                    cx,
                )
            })
            .collect();
        self.rows("mg-kinds", rows)
    }

    /// The gallery's own pictures first, then a file.
    fn source_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let mut grid = h_flex().flex_wrap().gap(px(6.0)).p(px(8.0));
        let mut any = false;
        for item in &self.bar.sources {
            let Some(path) = item.file_path.clone() else {
                continue;
            };
            let thumb = self.thumbs.get(&item.id).cloned();
            any = true;
            let outline = hsla(p.foreground);
            grid = grid.child(
                div()
                    .id(SharedString::from(format!("mg-from-{}", item.id)))
                    .role(gpui::Role::Button)
                    .aria_label(item.prompt.clone())
                    .size(px(64.0))
                    .rounded(px(6.0))
                    .overflow_hidden()
                    .bg(hsla(p.raised))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |style| style.border_color(outline))
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.set_source(&path, window, cx)),
                    )
                    .child(match thumb {
                        Some(thumb) => img(thumb)
                            .size_full()
                            .object_fit(ObjectFit::Cover)
                            .into_any_element(),
                        None => modal_icon("titlebar/photo.svg", 18.0, p.muted).into_any_element(),
                    }),
            );
        }
        let mut menu = v_flex().min_h_0();
        if any {
            menu = menu.child(self.heading(p, tr("From your gallery"))).child(
                div()
                    .id("mg-from-list")
                    .max_h(px(230.0))
                    .overflow_y_scroll()
                    .child(grid),
            );
        }
        menu.child(
            v_flex()
                .flex_none()
                .p(px(4.0))
                .border_t_1()
                .border_color(hsla(p.hairline))
                // A browser has no paths to give.
                .when(!cfg!(ghostex_web), |el| {
                    el.child(
                        self.row(
                            p,
                            "mg-from-file",
                            Some(
                                modal_icon("titlebar/folder-open.svg", 14.0, p.muted)
                                    .into_any_element(),
                            ),
                            tr("Choose a file…"),
                            None,
                            false,
                            act(|this, window, cx| this.pick_source_file(window, cx)),
                            cx,
                        ),
                    )
                })
                .child(
                    h_flex()
                        .h(px(32.0))
                        .px(px(8.0))
                        .gap(px(8.0))
                        .child(modal_icon("titlebar/link.svg", 14.0, p.muted))
                        .child(
                            div().flex_1().min_w_0().child(
                                Input::new(&self.ref_image_input)
                                    .with_size(ComponentSize::Small)
                                    .appearance(false)
                                    .bordered(false)
                                    .focus_bordered(false)
                                    .px(px(0.0))
                                    .text_size(px(13.0)),
                            ),
                        ),
                ),
        )
        .into_any_element()
    }

    fn pick_source_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(tr("Choose").into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let _ = this.update_in(cx, |this, window, cx| {
                this.set_source(&path.to_string_lossy(), window, cx)
            });
        })
        .detach();
    }

    fn shape_rows(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let now = self.picked_shape();
        SHAPES
            .iter()
            .enumerate()
            .map(|(index, (name, ratio, _))| {
                self.row(
                    p,
                    format!("mg-shape-{index}"),
                    Some(self.shape_mark(p, index, now == index)),
                    tr(name),
                    ratio.map(str::to_string),
                    now == index,
                    act(move |this, _, cx| {
                        this.bar.shape = SHAPES[index].1;
                        cx.notify();
                    }),
                    cx,
                )
            })
            .collect()
    }

    fn count_rows(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        (1..=4)
            .map(|count| {
                self.row(
                    p,
                    format!("mg-count-{count}"),
                    None,
                    count_words(count),
                    None,
                    self.bar.count == count,
                    act(move |this, _, cx| {
                        this.bar.count = count;
                        cx.notify();
                    }),
                    cx,
                )
            })
            .collect()
    }

    fn clip_rows(&self, p: &ModalPalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![self.heading(p, tr("Length"))];
        for seconds in [5, 8] {
            rows.push(self.row(
                p,
                format!("mg-clip-{seconds}"),
                None,
                super::sound::seconds_words(seconds),
                None,
                self.video_duration == seconds,
                act(move |this, _, cx| {
                    this.video_duration = seconds;
                    cx.notify();
                }),
                cx,
            ));
        }
        rows.push(self.heading(p, tr("Sharpness")));
        for resolution in ["480p", "720p", "1080p"] {
            rows.push(self.row(
                p,
                format!("mg-clip-{resolution}"),
                None,
                resolution,
                None,
                self.video_resolution == resolution,
                act(move |this, _, cx| {
                    this.video_resolution = resolution;
                    cx.notify();
                }),
                cx,
            ));
        }
        rows
    }

    fn sound_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let rows = ghostex_gx_protocol::media_sound::SoundType::ALL
            .into_iter()
            .map(|sound| {
                self.row(
                    p,
                    format!("mg-sound-{}", sound.id()),
                    None,
                    super::sound::sound_label(sound),
                    None,
                    self.sound.sound == sound,
                    act(move |this, window, cx| {
                        this.bar.menu = None;
                        this.set_sound_type(sound, window, cx);
                    }),
                    cx,
                )
            })
            .collect();
        self.rows("mg-sounds", rows)
    }

    fn voice_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let (voices, now) = self.voice_choices();
        let rows = voices
            .into_iter()
            .enumerate()
            .map(|(index, (name, note))| {
                self.row(
                    p,
                    format!("mg-voice-{index}"),
                    None,
                    name,
                    note,
                    now == Some(index),
                    act(move |this, _, cx| this.choose_voice(index, cx)),
                    cx,
                )
            })
            .collect();
        v_flex()
            .min_h_0()
            .child(self.rows("mg-voices", rows))
            .children(self.voice_sample(p).map(|sample| {
                div()
                    .flex_none()
                    .p(px(8.0))
                    .border_t_1()
                    .border_color(hsla(p.hairline))
                    .child(sample)
            }))
            .into_any_element()
    }

    fn language_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let (languages, now) = self.language_choices();
        let rows = languages
            .into_iter()
            .enumerate()
            .map(|(index, name)| {
                self.row(
                    p,
                    format!("mg-language-{index}"),
                    None,
                    name,
                    None,
                    now == Some(index),
                    act(move |this, _, cx| {
                        this.bar.menu = None;
                        this.choose_language(index, cx);
                    }),
                    cx,
                )
            })
            .collect();
        self.rows("mg-languages", rows)
    }

    fn length_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let (lengths, now) = self.length_choices();
        let mut rows: Vec<AnyElement> = lengths
            .into_iter()
            .map(|seconds| {
                self.row(
                    p,
                    format!("mg-length-{seconds}"),
                    None,
                    super::sound::seconds_words(seconds),
                    None,
                    now == Some(seconds),
                    act(move |this, _, cx| {
                        this.sound.seconds = Some(seconds);
                        this.close_menu(cx);
                    }),
                    cx,
                )
            })
            .collect();
        if self.length_is_a_wish() {
            rows.push(self.heading(p, tr("The model may make it a little longer or shorter.")));
        }
        self.rows("mg-lengths", rows)
    }

    /// Everything but the model behind one button, for the slim bar.
    fn options_menu(&self, p: &ModalPalette, cx: &mut Context<Self>) -> AnyElement {
        let mut rows = Vec::new();
        match self.kind {
            GenKind::Image | GenKind::Edit => {
                rows.push(self.heading(p, tr("Shape")));
                rows.extend(self.shape_rows(p, cx));
                rows.push(self.heading(p, tr("How many")));
                rows.extend(self.count_rows(p, cx));
            }
            GenKind::Video => rows.extend(self.clip_rows(p, cx)),
            GenKind::Audio => {}
        }
        self.rows("mg-options", rows)
    }
}

pub(super) fn count_words(count: u32) -> String {
    if count == 1 {
        tr("1 picture").to_string()
    } else {
        tr_args("{count} pictures", &[("count", &count.to_string())])
    }
}
