//! "Which model makes it": for pictures, edits, videos and sounds the model that comes first and the one
//! that steps in when it fails, each with its price. Only what is set up can be picked; any other
//! model of a service is typed by its name in the list's search.
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::{
    CONTROL_HEIGHT, DropdownAlign, DropdownRow, DropdownState, ROW_PADDING_X, ROW_PADDING_Y, icon,
    searchable_dropdown, settings_icon, settings_section, toggle_dropdown,
};
use super::super::super::palette::SettingsPalette;
use super::MediaGenTab;
use super::snapshot::{KINDS, ModelRef, SOUND_GROUPS, Snapshot};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, Div, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window, canvas,
    div, px,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Value, json};

/// First and "If that fails" of each kind.
pub(super) const MENU_COUNT: usize = 8;

type Menu = fn(&mut MediaGenTab) -> &mut DropdownState;

/// The dropdowns hold their state by a plain function.
const MENUS: [Menu; MENU_COUNT] = [
    menu::<0>, menu::<1>, menu::<2>, menu::<3>, menu::<4>, menu::<5>, menu::<6>, menu::<7>,
];

fn menu<const N: usize>(page: &mut MediaGenTab) -> &mut DropdownState {
    &mut page.menus[N]
}

/// Below this the two dropdowns go under the name, each with its own small label.
const TABLE_WIDTH: f32 = 700.0;
const DROPDOWN_WIDTH: f32 = 316.0;
const FIRST: &str = "First";
const SECOND: &str = "If that fails";

/// One line of a list: what saving it sends, what it says and what it costs.
#[derive(Clone)]
struct Pick {
    /// `provider:model`; empty for "Ask me each time" and "None".
    spec: String,
    name: String,
    price: String,
    group: Option<&'static str>,
}

impl MediaGenTab {
    pub(super) fn models_section(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let stacked = self.table_width.get() < TABLE_WIDTH;
        let mut rows = Vec::new();
        for (row, (kind, title)) in KINDS.into_iter().enumerate() {
            if kind == "audio" && !media.has_sound() {
                continue;
            }
            let first = self.model_dropdown(p, media, kind, false, row * 2, window, cx);
            let second = self.model_dropdown(p, media, kind, true, row * 2 + 1, window, cx);
            rows.push(table_row(p, title, first, second, row == 0, stacked));
        }
        let width = self.table_width.clone();
        let page = cx.entity_id();
        let top = rows.remove(0);
        let top = div()
            .relative()
            .w_full()
            .child(top)
            .child(
                canvas(
                    move |bounds, _, cx| {
                        let next = f32::from(bounds.size.width);
                        if (width.replace(next) - next).abs() > 0.5 {
                            cx.notify(page);
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .into_any_element();
        rows.insert(0, top);
        settings_section(p, "Which model makes it", None, None, rows)
    }

    #[allow(clippy::too_many_arguments)]
    fn model_dropdown(
        &mut self,
        p: &SettingsPalette,
        media: &Snapshot,
        kind: &'static str,
        second: bool,
        slot: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = MENUS[slot];
        let picked = if second {
            media.second(kind)
        } else {
            media.first(kind)
        };
        let nothing = Pick {
            spec: String::new(),
            name: ghostex_i18n::tr(match (second, kind) {
                (true, _) => "Nothing else",
                (false, "video") => "Ask me each time",
                (false, _) => "Ask me the first time",
            })
            .to_string(),
            price: String::new(),
            group: None,
        };
        let current = picked.map_or_else(
            || nothing.clone(),
            |picked| picked_line(media, kind, picked),
        );
        let mut picks = vec![nothing];
        picks.extend(ready_models(media, kind));
        // A model typed by its name, or of a service that isn't set up any more, stays in the list.
        if !picks.iter().any(|pick| pick.spec == current.spec) {
            picks.push(current.clone());
        }
        let selected = picks.iter().position(|pick| pick.spec == current.spec);
        let id = format!(
            "media-gen-{kind}-{}",
            if second { "second" } else { "first" }
        );
        let label = format!(
            "{}, {}",
            KINDS
                .iter()
                .find(|(known, _)| *known == kind)
                .map_or("", |(_, title)| ghostex_i18n::tr(title)),
            ghostex_i18n::tr(if second { SECOND } else { FIRST })
        );
        let dropdown = state(self);
        let (open, bounds) = (dropdown.open, dropdown.trigger_bounds.clone());
        let trigger = trigger(
            p,
            &id,
            label,
            &current,
            open,
            cx.listener(move |page: &mut Self, _: &ClickEvent, window, cx| {
                toggle_dropdown(
                    page,
                    state,
                    "Search, or type a model's name",
                    selected,
                    window,
                    cx,
                );
            }),
        );
        let popup = if open {
            self.model_list(
                p,
                &id,
                kind,
                second,
                &picks,
                &current.spec,
                state,
                window,
                cx,
            )
        } else {
            None
        };
        div()
            .w_full()
            .min_w_0()
            .child(
                div()
                    .w_full()
                    .on_children_prepainted(capture_child_bounds(bounds, 0))
                    .child(trigger),
            )
            .children(popup)
            .into_any_element()
    }

    #[allow(clippy::too_many_arguments)]
    fn model_list(
        &mut self,
        p: &SettingsPalette,
        id: &str,
        kind: &'static str,
        second: bool,
        picks: &[Pick],
        current: &str,
        state: Menu,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let query = state(self).query(cx).trim().to_string();
        let mut shown: Vec<Pick> = picks
            .iter()
            .filter(|pick| modal_select_filter_matches(&query, &pick.name))
            .cloned()
            .collect();
        let named = query.contains(':') || query.contains('/');
        if named && !picks.iter().any(|pick| pick.spec == query) {
            shown.push(Pick {
                name: ghostex_i18n::tr_args("Use “{model}”", &[("model", &query)]),
                spec: query,
                price: String::new(),
                group: None,
            });
        }
        let rows: Vec<DropdownRow> = shown
            .iter()
            .map(|pick| {
                let mut row = DropdownRow::new(pick.name.clone());
                row.hint = (!pick.price.is_empty()).then(|| pick.price.clone().into());
                row.group = pick
                    .group
                    .map(|group| ghostex_i18n::tr(group).to_string().into());
                row.checked = pick.spec == current;
                row
            })
            .collect();
        searchable_dropdown(
            p,
            format!("{id}-menu"),
            state(self),
            state,
            &rows,
            "Nothing found. You can type a model as provider:model.",
            DropdownAlign::End,
            Some(DROPDOWN_WIDTH.max(360.0)),
            false,
            None,
            move |page: &mut Self, index, _window, cx| {
                if let Some(pick) = shown.get(index) {
                    page.pick_model(kind, second, &pick.spec, cx);
                }
            },
            window,
            cx,
        )
    }

    fn pick_model(&mut self, kind: &str, second: bool, spec: &str, cx: &mut Context<Self>) {
        let model = if spec.is_empty() {
            Value::Null
        } else {
            json!(spec)
        };
        let patch = match (second, kind, spec.is_empty()) {
            (true, ..) => json!({ "kind": kind, "secondary": model }),
            // The video model that was picked stays, for the card that asks.
            (false, "video", true) => json!({ "videoAskBeforePick": true }),
            (false, "video", false) => {
                json!({ "kind": kind, "primary": model, "videoAskBeforePick": false })
            }
            (false, ..) => json!({ "kind": kind, "primary": model }),
        };
        self.change_config(patch, cx);
    }
}

/// The models of the services that work, plans first.
fn ready_models(media: &Snapshot, kind: &str) -> Vec<Pick> {
    let mut picks = Vec::new();
    for (mode, group) in [
        ("worker", "In your plans"),
        ("api", "Pay per picture, video or sound"),
    ] {
        for service in media
            .providers
            .iter()
            .filter(|service| service.mode == mode && service.works())
        {
            picks.extend(
                media
                    .models
                    .iter()
                    .filter(|model| model.provider == service.id && model.makes(kind))
                    .map(|model| Pick {
                        spec: model.spec.clone(),
                        name: model.name(&service.label),
                        price: model.price(kind),
                        // Few sound models make every kind of sound.
                        group: Some(
                            model
                                .sound_group()
                                .filter(|_| mode == "api")
                                .unwrap_or(group),
                        ),
                    }),
            );
        }
    }
    if kind == "audio" {
        let place = |pick: &Pick| {
            SOUND_GROUPS
                .iter()
                .position(|(_, group)| pick.group == Some(*group))
                .map_or(0, |place| place + 1)
        };
        picks.sort_by_key(place);
    }
    picks
}

/// What a closed dropdown says; for a service that can't make anything now, why.
fn picked_line(media: &Snapshot, kind: &str, picked: &ModelRef) -> Pick {
    let spec = picked.spec();
    let service = media.service(&picked.provider);
    let label = service.map_or(picked.provider.as_str(), |service| service.label.as_str());
    let model = media.models.iter().find(|model| model.spec == spec);
    let problem = service.and_then(|service| {
        let why = if service.works() {
            return None;
        } else if service.mode == "api" {
            "No key"
        } else if !service.configured {
            "Not installed"
        } else if !service.enabled {
            "Off"
        } else {
            "Signed out"
        };
        Some(ghostex_i18n::tr(why).to_string())
    });
    Pick {
        name: model.map_or_else(
            || format!("{} · {label}", picked.model),
            |model| model.name(label),
        ),
        price: problem
            .or_else(|| model.map(|model| model.price(kind)))
            .unwrap_or_default(),
        spec,
        group: None,
    }
}

fn trigger(
    p: &SettingsPalette,
    id: &str,
    label: String,
    current: &Pick,
    open: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut gpui::App) + 'static,
) -> AnyElement {
    let hover = p.raised_hover;
    let ring = ui_focus_ring_inset(p.ring);
    h_flex()
        .id(SharedString::from(format!("{id}-trigger")))
        .role(gpui::Role::ComboBox)
        .aria_label(label)
        .aria_value(current.name.clone())
        .aria_expanded(open)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |this| this.shadow(ring))
        .w_full()
        .h(px(CONTROL_HEIGHT))
        .px(px(12.0))
        .gap(px(8.0))
        .items_center()
        .rounded(px(MODAL_RADIUS_CONTROL))
        .border_1()
        .border_color(hsla(if open { p.focus_border } else { p.hairline }))
        .bg(hsla(p.raised))
        .text_size(px(14.0))
        .line_height(px(20.0))
        .text_color(hsla(p.foreground))
        .cursor_pointer()
        .hover(move |this| this.bg(hsla(hover)))
        .on_click(on_click)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(current.name.clone()),
        )
        .when(!current.price.is_empty(), |this| {
            this.child(
                div()
                    .flex_shrink_0()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(current.price.clone()),
            )
        })
        .child(settings_icon(icon::CHEVRON_DOWN, 16.0, p.muted).flex_shrink_0())
        .into_any_element()
}

/// A kind with its two dropdowns. The two headings stand above the first row only, or, in a
/// narrow window, over every dropdown.
fn table_row(
    p: &SettingsPalette,
    title: &'static str,
    first: AnyElement,
    second: AnyElement,
    headed: bool,
    stacked: bool,
) -> AnyElement {
    let heading = |text: &'static str| {
        div()
            .text_size(px(12.5))
            .line_height(px(16.0))
            .text_color(hsla(p.muted))
            .child(ghostex_i18n::tr(text))
    };
    let name = div()
        .text_size(px(14.0))
        .line_height(px(18.9))
        .text_color(hsla(p.foreground))
        .child(ghostex_i18n::tr(title));
    if stacked {
        let field = |label: &'static str, dropdown: AnyElement| {
            v_flex()
                .w_full()
                .gap(px(4.0))
                .child(heading(label))
                .child(dropdown)
        };
        return v_flex()
            .w_full()
            .px(px(ROW_PADDING_X))
            .py(px(12.0))
            .gap(px(8.0))
            .child(name)
            .child(field(FIRST, first))
            .child(field(SECOND, second))
            .into_any_element();
    }
    let column = |label: &'static str, dropdown: AnyElement| {
        v_flex()
            .flex_1()
            .min_w_0()
            .max_w(px(DROPDOWN_WIDTH))
            .gap(px(6.0))
            .when(headed, |column| column.child(heading(label)))
            .child(dropdown)
    };
    h_flex()
        .w_full()
        .px(px(ROW_PADDING_X))
        .py(px(ROW_PADDING_Y))
        .gap(px(10.0))
        // The name stands beside its dropdowns, not between the headings and them.
        .items_end()
        .justify_between()
        .child(
            h_flex()
                .h(px(CONTROL_HEIGHT))
                .w(px(96.0))
                .flex_shrink_0()
                .items_center()
                .child(name),
        )
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(10.0))
                .justify_end()
                .child(column(FIRST, first))
                .child(column(SECOND, second)),
        )
        .into_any_element()
}
