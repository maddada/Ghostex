//! Opening the board on one row, and the ring and blink that point at it.

use super::*;

/// The groups a card can be dragged to, with their titles, in the board's order (the core's
/// `GROUPS`; Removed only while it shows).
pub(super) const DROP_GROUPS: [(&str, &str); 7] = [
    ("ideas", "Backlog"),
    ("later", "To do"),
    (
        "needs",
        ghostex_gx_chat_core::extras::work_panel::ASKS_GROUP_NAME,
    ),
    ("blocked", "Blocked"),
    ("hold", "On hold"),
    ("moving", "In progress"),
    ("done", "Done today"),
];

/// A board pill's or Inbox count chip's click: the card or group to show, and what is left to do.
pub(crate) struct BoardFocus {
    pub(super) key: String,
    /// When set (clicking an Inbox header count chip, Q4681), highlight this group section and
    /// scroll it into view rather than ringing a single card.
    pub(super) group: Option<String>,
    pub(super) seq: u64,
    /// The board still has to open (done in the next frame, which has the window).
    pub(super) open: bool,
    /// Scroll attempts left; the card or group stops scrolling its list once it is in view.
    pub(super) tries: std::rc::Rc<std::cell::Cell<u8>>,
}

/// How long a shown card keeps its ring.
const FOCUS_RING_FOR: std::time::Duration = std::time::Duration::from_millis(2200);

/// How long a jumped-to group's outline takes to blink twice (fade in and out, twice).
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// User, of the Work panel opening at In progress from a status pill: "it's shifting the layout of
/// the in progress please lets not do this ... i just want a quick white outline that blinks twice
/// smoothly (fade in and out) on them". The tinted box with its padding is gone; a thin outline is
/// drawn outside the group as an overlay, so nothing inside moves. The user took the slower speed
/// (Q4951, about 1.8 s; "quick" was 1200) and "make the outline shifted 10px from left/right/bottom
/// please so it's not hugging items so close" ([`GROUP_BLINK_ROOM`]). Then, of its bottom edge
/// running into the next group's header: "please make it not overlap and also pls make the color
/// of the outline more transparent": the bottom edge is the group's own (its last card's 8 pt gap
/// below it), and the line peaks at [`GROUP_BLINK_PEAK`]. The phone's `GROUP_BLINK_MS`
/// (CoordinatorBoard.tsx) matches.
const GROUP_BLINK_FOR: std::time::Duration = std::time::Duration::from_millis(1800);

/// How far the outline sits outside the group on the left and right. The board's lists keep 10 pt
/// of padding inside their scroll area (`render_coordinator_board_dock`,
/// `coordinator_board_menu_body`), so the outline lands within it, never clipped. Its top and
/// bottom are the group's own edges: the groups above and below start right there, so going past
/// them would draw over their headers.
pub(super) const GROUP_BLINK_ROOM: f32 = 10.0;
/// The same for an Inbox section in the docked panel, whose rows keep 8 pt inside their own edges.
const SECTION_BLINK_ROOM: f32 = 2.0;

/// The outline's opacity at the top of each blink: a soft line, not a full white one.
const GROUP_BLINK_PEAK: f32 = 0.4;

/// The outline a jumped-to group blinks with: drawn [`GROUP_BLINK_ROOM`] outside the group's sides,
/// on its top and bottom edges (absolute, so the group's own padding, margin, fill and border stay
/// as they are), white in dark mode and near black in light mode, two smooth fades in and out over
/// [`GROUP_BLINK_FOR`], then gone. Keyed by the jump's `seq`, so a second click on the same pill
/// plays it again. `room` is [`GROUP_BLINK_ROOM`] for a group.
pub(super) fn group_blink_outline(
    id: &str,
    seq: u64,
    room: f32,
    p: &ChatAppearance,
    s: f32,
) -> impl IntoElement {
    use gpui::AnimationExt as _;
    let color: gpui::Hsla = if p.light {
        gpui::hsla(0.0, 0.0, 0.08, 1.0)
    } else {
        gpui::hsla(0.0, 0.0, 1.0, 1.0)
    };
    let room = px(-room * s);
    div()
        .absolute()
        .top_0()
        .left(room)
        .right(room)
        .bottom_0()
        .rounded(px(14.0 * s))
        .border(px(1.5 * s))
        .border_color(color)
        .opacity(0.0)
        .with_animation(
            gpui::SharedString::from(format!("chat-board-group-blink:{id}:{seq}")),
            gpui::Animation::new(GROUP_BLINK_FOR),
            move |outline, delta| {
                // sin² over two half-periods: 0 → 1 → 0 → 1 → 0, smooth at every turn.
                let wave = (delta * std::f32::consts::TAU).sin();
                outline.opacity(GROUP_BLINK_PEAK * wave * wave)
            },
        )
}

/// The Inbox section that lists what `group` holds (gx-chat-core `work_panel::in_inbox`).
fn inbox_section_of(group: &str) -> Option<&'static str> {
    match group {
        "needs" | "blocked" => Some("pings"),
        "moving" => Some("beingBuilt"),
        _ => None,
    }
}

impl NativeChatView {
    /// A jump to a group, or to a card in one, that the docked panel leaves to its Inbox points at
    /// that Inbox section instead, unfolded.
    fn focus_inbox_section(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.snapshot.clone();
        let Some(focus) = self.board.focus.as_mut() else {
            return;
        };
        let groups = board_rows(&snapshot["coordinatorBoard"], "groups");
        let covered = groups.iter().find(|group| {
            group["inInbox"] == true
                && match &focus.group {
                    Some(id) => group["id"] == id.as_str(),
                    None => (board_rows(group, "columnRows").iter())
                        .any(|row| row["key"] == focus.key.as_str()),
                }
        });
        let Some(group) = covered.map(|group| text(group, "id")) else {
            return;
        };
        let section = inbox_section_of(&group);
        focus.group = Some(group);
        let dock = &snapshot["workDock"];
        let (name, open) = match section {
            Some("pings") => ("pings", dock["pings"]["folded"] != true),
            Some(name) => (name, dock["beingBuilt"]["open"] == true),
            None => return,
        };
        if !self.effective_dock_section_open(name, open) {
            self.press_dock_section(name, false, cx);
        }
    }

    /// An Inbox section of the docked panel, scrolled to and outlined while a jump points at it.
    pub(in crate::app::native_chat) fn inbox_section_shown(
        &self,
        name: &str,
        section: AnyElement,
        p: &ChatAppearance,
    ) -> AnyElement {
        let focus = (self.board.focus.as_ref())
            .filter(|_| self.board.drawing_panel.get())
            .filter(|focus| focus.group.as_deref().and_then(inbox_section_of) == Some(name));
        let Some(focus) = focus else {
            return section;
        };
        let s = p.scale;
        div()
            .relative()
            .w_full()
            .min_w_0()
            .child(scroll_into_view(
                self.board.scroll.clone(),
                focus.tries.clone(),
                0.0,
                s,
            ))
            .child(section)
            .child(group_blink_outline(
                name,
                focus.seq,
                SECTION_BLINK_ROOM,
                p,
                s,
            ))
            .into_any_element()
    }

    /// A new board pill click in `snapshot` (its board's `focus.seq` moved since `before`): the
    /// board opens at that card. A chat seen for the first time leaves an older click alone.
    pub(in crate::app::native_chat) fn adopt_board_focus(
        &mut self,
        before: &Value,
        cx: &mut Context<Self>,
    ) {
        let focus = &self.snapshot["coordinatorBoard"]["focus"];
        let Some(seq) = focus["seq"].as_u64() else {
            return;
        };
        let key = focus["key"].as_str().unwrap_or_default();
        let group = focus["group"]
            .as_str()
            .filter(|g| !g.is_empty())
            .map(str::to_string);
        if key.is_empty() && group.is_none() {
            return;
        }
        if !before["coordinatorBoard"].is_object()
            || before["coordinatorBoard"]["focus"]["seq"].as_u64() == Some(seq)
        {
            return;
        }
        self.board.focus = Some(BoardFocus {
            key: key.to_string(),
            group,
            seq,
            open: true,
            tries: std::rc::Rc::new(std::cell::Cell::new(4)),
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(FOCUS_RING_FOR).await;
            let _ = this.update(cx, |this, cx| {
                if this
                    .board
                    .focus
                    .as_ref()
                    .is_some_and(|focus| focus.seq == seq)
                {
                    this.board.focus = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Opens the board for a board pill's click, the way the Board pill would, unless it is open.
    pub(super) fn open_board_for_focus(
        &mut self,
        p: &ChatAppearance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A count on the dock's status line: the list floats over the chat at that group, the
        // transcript staying as it is (the user's "when i click to see what's in progress let's
        // show it floating, let's not expand it in the chat transcript").
        if let Some(at) = self.board.float_at.take() {
            if self.board.open {
                self.board.open = false;
            }
            if !self.chat_menu_is_open(BOARD_TRIGGER) {
                cx.defer_in(window, move |this, window, cx| {
                    this.toggle_pill_menu(BOARD_MENU, at, window, cx);
                });
            }
            return;
        }
        // Like the header's Work button, it docks in place of Session details: that panel's
        // width doesn't count against docking, and it goes away once Work docks.
        if self.session_details.wanted {
            self.session_details.docked = false;
        }
        if self.board_view() == COLUMNS_VIEW {
            if !self.chat_menu_is_open(BOARD_COLUMNS_TRIGGER) {
                self.open_board_columns_after_dock(window, cx);
            }
        } else if self.board_fits(p) {
            self.board.open = true;
            self.work_panel_takes_the_spot(cx);
            self.focus_inbox_section(cx);
        } else if !self.chat_menu_is_open(BOARD_TRIGGER) {
            // Under the header's Work button, as that button opens it (or the pane's corner).
            let anchor = self.work_card_anchor();
            cx.defer_in(window, move |this, window, cx| {
                this.open_work_card_under(anchor, window, cx);
            });
        }
    }
}
