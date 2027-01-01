//! The page: how many of the twenty are there, the badges by group, and the card of one badge.

use ghostex_i18n::{Language, language, tr, tr_args, tr_sent};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, FocusHandle, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, WeakEntity, Window, div, img, px, relative,
};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

use super::board::{Badge, Board, ask, note_achievement, take_open_with};
use super::full_set::Prize;
use crate::GhostexGpuiApp;
use crate::app::helpers::workspace_column_background;
use crate::app::window::native_modal_kit::{
    ModalButtonTone, ModalPalette, hsla, modal_action_button, modal_icon,
};

const TILE_WIDTH: f32 = 124.0;
const TILE_BADGE: f32 = 76.0;
const CARD_BADGE: f32 = 148.0;
/// How often a locked ghost is poked before it says Boo.
const POKES: u32 = 5;

pub(crate) struct AchievementsPage {
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,
    pub(super) board: Option<Board>,
    failed: bool,
    /// The badge whose card is open.
    open: Option<String>,
    /// The locked badge poked last, and how often in a row.
    poked: (String, u32),
    pub(super) prize: Prize,
}

impl AchievementsPage {
    pub(super) fn new(app: WeakEntity<GhostexGpuiApp>, cx: &mut Context<Self>) -> Self {
        let mut page = Self {
            app,
            focus: cx.focus_handle(),
            board: None,
            failed: false,
            open: take_open_with(),
            poked: Default::default(),
            prize: Prize::default(),
        };
        page.load(cx);
        page
    }

    pub(super) fn show_asked_badge(&mut self, cx: &mut Context<Self>) {
        if let Some(id) = take_open_with() {
            self.open = Some(id);
        }
        self.load(cx);
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let answer = ask(json!({})).await;
            let _ = this.update(cx, |page, cx| {
                let board = answer.as_ref().and_then(Board::read);
                page.failed = board.is_none();
                if board.is_some() {
                    page.board = board;
                }
                if page.board.as_ref().is_some_and(Board::full) {
                    page.load_prize(cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn palette(&self, cx: &gpui::App) -> ModalPalette {
        match self.app.upgrade() {
            Some(app) => app.read(cx).gpui_native_panel_palette(),
            None => {
                ModalPalette::resolve(crate::app::helpers::chrome_uses_light_appearance(), None)
            }
        }
    }

    fn press_badge(&mut self, id: &str, cx: &mut Context<Self>) {
        self.open = Some(id.to_string());
        crate::app::helpers::telemetry::record_gpui_achievement_action_telemetry(
            "badge_viewed",
            Some(id),
        );
        cx.notify();
    }

    fn poke(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.open.clone() else {
            return;
        };
        let locked = self
            .board
            .as_ref()
            .and_then(|board| board.badge(&id))
            .is_some_and(|badge| !badge.earned());
        if !locked {
            return;
        }
        if self.poked.0 != id {
            self.poked = (id, 0);
        }
        self.poked.1 += 1;
        if self.poked.1 == POKES {
            note_achievement("boo", cx);
        }
        cx.notify();
    }

    fn render_top(&self, p: &ModalPalette, board: &Board) -> AnyElement {
        let share = (board.earned as f32 / board.needed.max(1) as f32).min(1.0);
        v_flex()
            .gap(px(4.0))
            .child(
                h_flex()
                    .w_full()
                    .items_baseline()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(20.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(tr("Achievements")),
                    )
                    .child(
                        div()
                            .id("achievements-count")
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(hsla(p.foreground))
                            .child(count(board.earned, board.needed)),
                    ),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(hsla(p.muted))
                    .child(tr(
                        "Kept on your computers. Nobody else sees them unless you share them.",
                    )),
            )
            .child(
                div()
                    .mt(px(8.0))
                    .w_full()
                    .h(px(6.0))
                    .rounded(px(3.0))
                    .overflow_hidden()
                    .bg(hsla(p.foreground).opacity(0.1))
                    .child(
                        div()
                            .h_full()
                            .w(relative(share))
                            .rounded(px(3.0))
                            .bg(hsla(p.foreground).opacity(0.75)),
                    ),
            )
            .into_any_element()
    }

    fn render_tile(&self, p: &ModalPalette, badge: &Badge, cx: &mut Context<Self>) -> AnyElement {
        let id = badge.id.clone();
        let wash = hsla(p.foreground).opacity(0.06);
        let (name, label) = said(badge);
        v_flex()
            .id(SharedString::from(format!("achievement-{}", badge.id)))
            .role(gpui::Role::Button)
            .aria_label(format!("{name}, {label}"))
            .w(px(TILE_WIDTH))
            .py(px(10.0))
            .px(px(6.0))
            .gap(px(7.0))
            .items_center()
            .rounded(px(10.0))
            .cursor_pointer()
            .hover(move |tile| tile.bg(wash))
            .on_click(cx.listener(move |page, _, _, cx| page.press_badge(&id, cx)))
            .child(img(SharedString::from(badge.picture(false))).size(px(TILE_BADGE)))
            .child(
                div()
                    .w_full()
                    .text_center()
                    .text_size(px(12.5))
                    .line_height(px(16.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(hsla(if badge.earned() {
                        p.foreground
                    } else {
                        p.muted
                    }))
                    .child(name),
            )
            .when(!badge.earned() && badge.needed > 1, |tile| {
                tile.child(
                    div()
                        .mt(px(-4.0))
                        .text_size(px(12.0))
                        .text_color(hsla(p.muted))
                        .child(count(badge.progress, badge.needed)),
                )
            })
            .into_any_element()
    }

    fn render_group(
        &self,
        p: &ModalPalette,
        name: &str,
        badges: &[&Badge],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let tiles: Vec<_> = badges
            .iter()
            .map(|badge| self.render_tile(p, badge, cx))
            .collect();
        v_flex()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(hsla(p.foreground))
                    .child(tr_sent(name)),
            )
            .child(
                // The tiles' own inset is outside the column, so the first badge stands under the
                // heading.
                h_flex()
                    .mx(px(-6.0))
                    .flex_wrap()
                    .items_start()
                    .gap(px(4.0))
                    .children(tiles),
            )
            .into_any_element()
    }

    /// The card of one badge, over the page.
    fn render_card(&self, p: &ModalPalette, badge: &Badge, cx: &mut Context<Self>) -> AnyElement {
        let (name, _) = said(badge);
        let how: SharedString = if badge.hidden() {
            tr("You find this one by accident.").to_string().into()
        } else {
            tr_sent(&badge.how).into()
        };
        let state = match &badge.earned_at {
            Some(at) => tr_args("Earned on {day}", &[("day", &day(at))]),
            None if badge.needed > 1 => count(badge.progress, badge.needed),
            None => tr("Not yet").to_string(),
        };
        let pokes = if self.poked.0 == badge.id {
            self.poked.1
        } else {
            0
        };
        // A poked ghost ducks a little, back and forth.
        let ducks = if pokes % 2 == 1 { 6.0 } else { 0.0 };
        let mut buttons = Vec::new();
        if let Some(goes) = Goes::of(badge).filter(|_| !badge.earned()) {
            buttons.push(modal_action_button(
                p,
                "achievement-card-go",
                goes.label(),
                None,
                ModalButtonTone::Primary,
                false,
                move |page: &mut Self, window, cx| page.go(goes, window, cx),
                cx,
            ));
        }
        buttons.push(modal_action_button(
            p,
            "achievement-card-close",
            "Close",
            None,
            ModalButtonTone::Neutral,
            false,
            |page: &mut Self, _, cx| page.close_card(cx),
            cx,
        ));
        div()
            .id("achievement-card-behind")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::black().opacity(0.45))
            .occlude()
            .on_click(cx.listener(|page, _, _, cx| page.close_card(cx)))
            .child(
                v_flex()
                    .id("achievement-card")
                    .w(px(340.0))
                    .max_w(relative(0.92))
                    .p(px(22.0))
                    .items_center()
                    .rounded(px(14.0))
                    .border_1()
                    .border_color(hsla(p.hairline))
                    .bg(hsla(p.solid_surface))
                    .shadow_lg()
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("achievement-card-badge")
                            .size(px(CARD_BADGE + 6.0))
                            .pt(px(ducks))
                            .on_click(cx.listener(|page, _, _, cx| {
                                cx.stop_propagation();
                                page.poke(cx);
                            }))
                            .child(
                                img(SharedString::from(badge.picture(true))).size(px(CARD_BADGE)),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(12.0))
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(hsla(p.foreground))
                            .child(name),
                    )
                    .child(
                        div()
                            .mt(px(6.0))
                            .text_center()
                            .text_size(px(13.5))
                            .line_height(px(19.0))
                            .text_color(hsla(p.foreground).opacity(0.85))
                            .child(how),
                    )
                    .child(
                        div()
                            .mt(px(8.0))
                            .text_size(px(12.5))
                            .text_color(hsla(p.muted))
                            .child(state),
                    )
                    .child(
                        h_flex()
                            .mt(px(18.0))
                            .w_full()
                            .gap(px(8.0))
                            .children(buttons),
                    ),
            )
            .into_any_element()
    }

    fn close_card(&mut self, cx: &mut Context<Self>) {
        self.open = None;
        self.poked = Default::default();
        cx.notify();
    }

    fn go(&mut self, goes: Goes, window: &mut Window, cx: &mut Context<Self>) {
        let badge_id = self.open.clone();
        self.close_card(cx);
        crate::app::helpers::telemetry::record_gpui_achievement_action_telemetry(
            "badge_action_pressed",
            badge_id.as_deref(),
        );
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let settings =
            |page: &str| json!({ "modal": "settings", "type": "open", "initialTab": page });
        // Once this page is done drawing: the page it goes to takes this one's place.
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| match goes {
                Goes::Coordinator => {
                    app.leave_achievements_page(cx);
                    app.start_new_coordinator_draft(None, cx);
                }
                Goes::Inbox => app.show_inbox_page(cx),
                Goes::Search => app.run_sidebar_rail_item("search", None, window, cx),
                Goes::Phone => app.open_connect_phone(cx),
                Goes::Settings(page, _) => app.open_app_modal_from_bridge(settings(page), cx),
            })
        });
    }
}

/// Where a badge's card can take the user.
#[derive(Clone, Copy)]
enum Goes {
    Coordinator,
    Inbox,
    Search,
    Phone,
    Settings(&'static str, &'static str),
}

impl Goes {
    fn of(badge: &Badge) -> Option<Self> {
        Some(match badge.id.as_str() {
            "captain-on-deck" => Self::Coordinator,
            "first-look" | "for-your-eyes" | "talking-back" => Self::Inbox,
            "found-it" => Self::Search,
            "pocket-captain" => Self::Phone,
            "two-places-at-once" => Self::Settings("remote", "Open Devices"),
            "secret-sauce" => Self::Settings("boosts", "Open Boosts"),
            "look-no-hands" => Self::Settings("browserUse", "Open Browser Use"),
            "head-in-the-clouds" => Self::Settings("cloudBoxes", "Open Cloud Boxes"),
            _ => return None,
        })
    }

    fn label(self) -> &'static str {
        match self {
            Self::Coordinator => "Start a coordinator",
            Self::Inbox => "Open the Inbox",
            Self::Search => "Open Search",
            Self::Phone => "Connect your phone",
            Self::Settings(_, label) => label,
        }
    }
}

/// A badge's name and its state in words.
fn said(badge: &Badge) -> (SharedString, &'static str) {
    if badge.hidden() {
        (tr("Secret").to_string().into(), tr("not found yet"))
    } else if badge.earned() {
        (tr_sent(&badge.name).into(), tr("earned"))
    } else {
        (tr_sent(&badge.name).into(), tr("not earned yet"))
    }
}

fn count(done: u64, of: u64) -> String {
    tr_args(
        "{earned} of {needed}",
        &[("earned", &done.to_string()), ("needed", &of.to_string())],
    )
}

/// The day of `2026-12-27T…` as "27 December 2026"; in another language as it came, 2026-12-27.
pub(super) fn day(at: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let at = at.get(..10).unwrap_or(at);
    if language() != Language::English {
        return at.to_string();
    }
    let mut parts = at.split('-');
    let mut next = || parts.next().and_then(|part| part.parse::<usize>().ok());
    match (next(), next(), next()) {
        (Some(year), Some(month @ 1..=12), Some(day)) => {
            format!("{day} {} {year}", MONTHS[month - 1])
        }
        _ => at.to_string(),
    }
}

impl Render for AchievementsPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = self.palette(cx);
        let body = match self.board.clone() {
            Some(board) => {
                let mut groups: Vec<_> = board
                    .groups()
                    .into_iter()
                    .map(|(name, badges)| self.render_group(&p, name, &badges, cx))
                    .collect();
                if board.full() {
                    groups.insert(0, self.render_prize(&p, &board, cx));
                } else {
                    groups.push(render_extras_line(&p));
                }
                v_flex()
                    .w_full()
                    .gap(px(22.0))
                    .child(self.render_top(&p, &board))
                    .children(groups)
                    .into_any_element()
            }
            None => div()
                .text_size(px(13.0))
                .text_color(hsla(p.muted))
                .child(if self.failed {
                    tr("Ghostex could not read your badges. Open this page again.")
                } else {
                    tr("Loading\u{2026}")
                })
                .into_any_element(),
        };
        let open = self.open.as_deref();
        let card = open
            .and_then(|id| self.board.as_ref()?.badge(id).cloned())
            .map(|badge| self.render_card(&p, &badge, cx));
        v_flex()
            .id("ghostex-achievements-page")
            .track_focus(&self.focus)
            .relative()
            .size_full()
            .bg(workspace_column_background())
            .on_key_down(cx.listener(|page, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key != "escape" {
                    return;
                }
                cx.stop_propagation();
                if page.open.is_some() {
                    page.close_card(cx);
                } else if let Some(app) = page.app.upgrade() {
                    // Leaving drops this page, so not while it is being updated.
                    cx.defer(move |cx| app.update(cx, |app, cx| app.leave_achievements_page(cx)));
                }
            }))
            .child(
                div()
                    .id("ghostex-achievements-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(860.0))
                            .mx_auto()
                            .px(px(24.0))
                            .pt(px(24.0))
                            .pb(px(40.0))
                            .child(body),
                    ),
            )
            .children(card)
    }
}

fn render_extras_line(p: &ModalPalette) -> AnyElement {
    h_flex()
        .gap(px(7.0))
        .text_size(px(13.0))
        .text_color(hsla(p.muted))
        .child(modal_icon("titlebar/lock.svg", 14.0, p.muted))
        .child(tr("A dozen extras show up here once you have all 20."))
        .into_any_element()
}
