//! The box an amount of money is typed in, alone (`$ [0.25] each`) or as the limit of
//! `spent_of_limit`. It saves on Enter or when it is left, never while a number is half typed; what
//! isn't an amount brings back the one that is kept.
use super::super::super::native_modal_kit::*;
use super::super::palette::SettingsPalette;
use super::slider::settings_number_input;
use super::{FieldStates, SettingsPage, skeleton};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, Focusable as _, IntoElement as _,
    ParentElement as _, SharedString, Styled as _, Window, div, px,
};
use gpui_component::h_flex;
use gpui_component::input::{InputEvent, InputState};

/// The sizes of `spent_of_limit`'s box and its "a day", so the boxes of a group stand under each
/// other.
const BOX_WIDTH: f32 = 72.0;
const UNIT_WIDTH: f32 = 52.0;

/// The box of one amount.
pub(crate) struct MoneyFieldState {
    input: Entity<InputState>,
    /// The kept amount it was last filled with; empty to fill it again.
    shown: String,
    kept: f64,
}

/// "20", or "20.50".
pub(crate) fn plain_amount(usd: f64) -> String {
    if (usd * 100.0).round() % 100.0 == 0.0 {
        format!("{usd:.0}")
    } else {
        format!("{usd:.2}")
    }
}

/// "$1.20", "$5", or "under $0.01".
pub(crate) fn dollars(usd: f64) -> String {
    if usd > 0.0 && (usd * 100.0).round() < 1.0 {
        ghostex_i18n::tr("under $0.01").to_string()
    } else {
        format!("${}", plain_amount(usd))
    }
}

/// What was spent, always with its cents: "$1.00", or "under $0.01".
pub(crate) fn spent_dollars(usd: f64) -> String {
    if usd > 0.0 && (usd * 100.0).round() < 1.0 {
        dollars(usd)
    } else {
        format!("${usd:.2}")
    }
}

/// The dollars in what was typed: "7.50", "7,50", "$ 7.5" and "1,000" all work.
fn typed_dollars(typed: &str) -> Option<f64> {
    let mut text: String = typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '$')
        .collect();
    match (text.rfind(','), text.rfind('.')) {
        // Both: the last one starts the cents.
        (Some(comma), Some(dot)) => {
            let (thousands, cents) = if comma > dot { ('.', ',') } else { (',', '.') };
            text.retain(|c| c != thousands);
            text = text.replace(cents, ".");
        }
        (Some(comma), None) => {
            let groups_thousands = text.len() - comma == 4 && !text.starts_with('0');
            text = text.replace(',', if groups_thousands { "" } else { "." });
        }
        _ => {}
    }
    text.parse::<f64>().ok().filter(|usd| usd.is_finite())
}

/// `$ [5] a day`. `on_save` gets an amount in whole cents, from 0 to `most`, that differs from
/// `kept`. While `to_come`, `kept` is only a likely amount: the box is a skeleton.
#[allow(clippy::too_many_arguments)]
pub(crate) fn money_field<V: SettingsPage>(
    page: &mut V,
    p: &SettingsPalette,
    id: &'static str,
    kept: f64,
    most: f64,
    after: &'static str,
    to_come: bool,
    on_save: impl Fn(&mut V, f64, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> AnyElement {
    let input = money_input(page, id, kept, most, on_save, window, cx);
    let mut amount = settings_number_input(p, &input, BOX_WIDTH, window, cx);
    if to_come {
        amount = skeleton(p, amount).flex_shrink_0().into_any_element();
    }
    h_flex()
        .flex_shrink_0()
        .items_center()
        .gap(px(8.0))
        .child(quiet(p, "$"))
        .child(amount)
        .child(quiet(p, ghostex_i18n::tr(after).to_string()).min_w(px(UNIT_WIDTH)))
        .into_any_element()
}

fn quiet(p: &SettingsPalette, text: impl Into<SharedString>) -> gpui::Div {
    div()
        .flex_shrink_0()
        .text_size(px(13.0))
        .text_color(hsla(p.muted))
        .child(crate::app::window::native_modal_kit::tr_text(text))
}

/// The box alone, for `spent_of_limit`.
pub(crate) fn money_input<V: SettingsPage>(
    page: &mut V,
    id: &'static str,
    kept: f64,
    most: f64,
    on_save: impl Fn(&mut V, f64, &mut Context<V>) + 'static,
    window: &mut Window,
    cx: &mut Context<V>,
) -> Entity<InputState> {
    let key = SharedString::from(id);
    let text = plain_amount(kept);
    if !page.field_states().money.contains_key(&key) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(text.clone()));
        let subscription = cx.subscribe_in(&input, window, {
            let key = key.clone();
            move |page: &mut V, input, event: &InputEvent, _window, cx| {
                if !matches!(event, InputEvent::Blur | InputEvent::PressEnter { .. }) {
                    return;
                }
                let typed = typed_dollars(input.read(cx).value().as_ref());
                let Some(state) = page.field_states().money.get_mut(&key) else {
                    return;
                };
                // The box shows what is kept now, also after an amount that was refused.
                state.shown.clear();
                let kept = state.kept;
                if let Some(usd) = typed
                    .map(|usd| (usd * 100.0).round() / 100.0)
                    .filter(|usd| (0.0..=most).contains(usd) && *usd != kept)
                {
                    on_save(page, usd, cx);
                }
                cx.notify();
            }
        });
        let states: &mut FieldStates = page.field_states();
        states.subscriptions.push(subscription);
        states.money.insert(
            key.clone(),
            MoneyFieldState {
                input,
                shown: text.clone(),
                kept,
            },
        );
    }
    let state = page.field_states().money.get_mut(&key).expect("made above");
    state.kept = kept;
    let input = state.input.clone();
    let refill = state.shown != text;
    // Enter keeps the box focused, so an amount that wasn't taken goes back right away; while
    // something is being typed, a new kept amount waits.
    let given_up = state.shown.is_empty();
    if refill && (given_up || !input.read(cx).focus_handle(cx).is_focused(window)) {
        state.shown = text.clone();
        input.update(cx, |input, cx| input.set_value(text, window, cx));
    }
    input
}

/// Puts the keyboard in the box `id` with its amount selected ("Raise the Limit").
pub(crate) fn focus_money_field<V: SettingsPage>(
    page: &mut V,
    id: &'static str,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    if let Some(state) = page.field_states().money.get(&SharedString::from(id)) {
        state.input.clone().update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }
}
