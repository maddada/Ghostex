//! The board as the renderers get it: groups, rows, tags and answers.

use super::*;

/// The pill's id; its renderers open the board instead of a pill menu.
pub const BOARD_PILL: &str = "board";

/// Rows a group shows before its "N more".
pub const GROUP_ROWS: usize = 5;

/// Each group's id and title, in the board's order.
pub(super) const GROUPS: [(&str, &str); 8] = [
    // The `ideas` group, shown as Backlog. User: "rename Ideas to Backlog in the board please".
    ("ideas", "Backlog"),
    ("later", "To do"),
    ("needs", crate::extras::work_panel::ASKS_GROUP_NAME),
    ("blocked", "Blocked"),
    // Waiting on something outside: the user's 2026-11-06 words on server/src/coordinators/board.rs
    // `BOARD_GROUPS`. No pill of its own: nothing in it needs the user.
    ("hold", "On hold"),
    // CDXC:Coordinators 2026-11-07 DECISION:
    // User, with a screenshot of the board's side list showing "Moving 3": "rename to in progress
    // please". The board's `moving` group is read as In progress everywhere (side list, Columns
    // overlay, pill tooltip, phone sheet, `ghostex coordinator board` and its help, the playbook
    // and the docs). The stored key stays `moving`; `in-progress` is accepted as an alias by
    // `parse_group` (server/src/coordinators/board.rs). The Unified sidebar's Moving shelf is a
    // different thing and keeps its name.
    ("moving", "In progress"),
    ("done", "Done today"),
    ("removed", "Removed"),
];

/// Groups folded until the reader opens them.
pub(super) fn folded_by_default(group: &str) -> bool {
    matches!(group, "done" | "ideas" | "removed")
}

/// One chip on a row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardTag {
    /// `pr`, `issue`, `linear`, `link`, `branch`, `release`, or `question` (its Q tags).
    pub kind: String,
    pub label: String,
    /// How it is tinted: `question`, `good`, `bad`, `running`, `merged`, `closed`, `held` or ""
    /// (muted).
    pub tone: String,
    /// What a click on the chip does (a PR opens), or `null`.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub command: Value,
    /// The chip's full words for its tooltip (a PR's title, a release's whole name), "" for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    /// A `userTag` chip's own colour (`#rrggbb`) and glyph (`titlebar/<icon>.svg`), as the
    /// sidebar draws the tag; "" for every other chip.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
}

/// One row of a card's menu (right-click, the ⋯ button, a long press on the phone).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardMenuItem {
    pub label: String,
    /// `titlebar/<icon>.svg` on the desktop, the phone's glyph of the same name.
    pub icon: String,
    /// What picking it sends, `null` for `Tags`, which lists the board's `tagOptions` instead.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub command: Value,
    /// `tags` for the row that opens the tag list, "" otherwise.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub submenu: String,
    /// Remove: drawn in the destructive red where the platform does.
    #[serde(default)]
    pub destructive: bool,
}

/// One tag the Tags list offers: the sidebar's session tags (server/src/coordinators/board.rs
/// `add_tag_looks`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardTagOption {
    pub value: String,
    pub label: String,
    pub icon: String,
    pub color: String,
}

/// One line of work.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardRow {
    pub key: String,
    pub title: String,
    /// Its latest status in one line.
    pub detail: String,
    /// How long ago it last moved ("4m", "23h").
    pub age: String,
    pub tags: Vec<BoardTag>,
    /// What a click on the card itself does (a question jumps to its card), or `null`: a thread
    /// opens only from its agent button, a link only from its chip.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub command: Value,
    /// What the agent button sends to open the thread, or `null` for a row that is no thread.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub open_thread: Value,
    /// The thread's agent icon (`agent-icons/<icon>.svg`), "" for a row that is no thread.
    #[serde(default)]
    pub agent_icon: String,
    /// It waits on an approval, which takes the sidebar's red.
    pub needs_approval: bool,
    /// What the two-click × sends (`coordinatorBoardChange`, op `drop`), or `null` for a row that
    /// cannot be removed (a question, a row already under Removed).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub remove: Value,
    /// What Restore sends on a row under Removed, else `null`.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub restore: Value,
    /// The Markdown link Reference in chat (or an ⌥-click) puts in the chat box, so the user can
    /// comment on it:
    /// `[title](board:B4)` for an item, the thread's session ref for a thread (the + mention's
    /// form), `[title](question:Q12)` for a question and `[title](page:<id>)` for a Live page.
    #[serde(default)]
    pub reference: String,
    /// What Copy reference copies when it differs from `reference`: a question's link with this
    /// chat's session in it (`question:G9jt7.Q12`), so it works pasted in another chat. "" copies
    /// `reference`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub copied_reference: String,
    /// The coordinator's own line for it, which the second line shows when it has no links.
    #[serde(default)]
    pub note: String,
    /// One-click answers for an item that asks the user something; the second line shows them in
    /// place of the links.
    #[serde(default)]
    pub answers: Vec<BoardAnswer>,
    /// Muted words before the answers: the work a Work panel ask belongs to and whether it holds
    /// it up ("iPhone push · Holds it up", work_panel.rs); "" elsewhere.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub lead: String,
    /// A work item ask's item pills (work_cards/actions.rs `item_pills`): the opened card leads its answers
    /// with them; `null` for anything else.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub item_pills: Value,
    /// What an opened card with item pills says on its line in place of `detail` (which names the
    /// item the pills carry): "" for nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub open_line: String,
    /// A work item ask's longer explanation under its short title (`item ask --detail`), which
    /// an opened card shows in the quieter colour; "" elsewhere.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// A work item ask's title's links as word runs (`questions::form_links::word_runs`), null
    /// when it has none.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub title_runs: Value,
    /// The words a Reply gave a work item ask (none of its answers), which its Reply button
    /// shows; "" when an answer was picked or none was given.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub replied: String,
    /// How much a Ghostex page still asks, drawn after its title in the quieter colour
    /// ("0/14", "10/16" answered; work_cards/questions.rs `page_count`); ""
    /// for anything else.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub count: String,
    /// The card is open: it shows its whole line of work and its buttons (one card at a time).
    #[serde(default)]
    pub expanded: bool,
    /// What a plain click on the card sends: it opens the card, or closes it when it is open.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub toggle: Value,
    /// What the menu's first row opens (its thread, its link, its question), with its words ("Open
    /// thread", "Open PR #214"); `null` and "" for neither. The opened card itself shows no Open
    /// button: its link chip and agent button already open these (each thing once, 2026-11-06).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub open: Value,
    #[serde(default)]
    pub open_label: String,
    /// What a click on the opened card's body (not its title line, which shuts it, nor a button)
    /// opens: a page (`openResource` with its `page`, opened at once by the renderer), a form's
    /// popup, the thread, a work item ask's own panel (`openWorkAsk`, which the renderer opens:
    /// the desktop's dock_ask_modal.rs), the item's first link, else the turn that last changed
    /// it (`showInChat`); `null` for nothing.
    ///
    /// CDXC:Coordinators 2026-11-18 DECISION:
    /// User, of an opened page card in the Work panel whose body did nothing on a click: "make
    /// this one open when i click on it". A plain click on a closed card still opens it in place
    /// (2026-11-06); the opened card's body now opens what it points to, and its buttons, chips
    /// and answers keep their own actions.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub go: Value,
    /// What Mark done sends, `null` for a card that is done already (or a question).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub done: Value,
    /// What a drag of the card onto another group sends once the renderer adds `"group"`, `null`
    /// for a card that cannot move (a question).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub move_to: Value,
    /// The user's tag (one of the sidebar's), "" for none.
    #[serde(default)]
    pub tag: String,
    /// What picking a tag sends once the renderer adds `"tag"` ("" clears it), `null` for a card
    /// that cannot be tagged here (a question, a thread on another computer).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub set_tag: Value,
    /// The card's menu, in order: Open, Mention in chat, Tags, Mark done, Remove (or Restore).
    #[serde(default)]
    pub menu: Vec<BoardMenuItem>,
    /// What the opened card offers besides Mention, the same as the dock's opened row
    /// (`work_cards::panel_actions`): `{reply, open, showInChat, dismiss, snooze}`, `null` for none.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub actions: Value,
    /// A Needs you card's row as the dock above the chat box shows it (`work_cards::dock_with`'s
    /// row with the same key, or for a thread, which the dock never lists, a row in that shape:
    /// its agent, title, age and Open), which the renderer draws with the dock row's own code,
    /// wrapped over as many lines as it needs; `null` in every other group.
    ///
    /// CDXC:Coordinators 2026-11-19 DECISION:
    /// User, of three ways to mark a card's type (Q4174): "more similar to the ones in the dock pls
    /// but multi line, what ur showing is too different". A Needs you card is the dock's row for
    /// it: the same mark, title line, answers and Open, wrapping instead of cut to one line.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub dock: Value,
    /// Q635 Option A: plain subtitle line saying where a finished item landed (`"In your app after
    /// the next rebuild"`, `"In your app · PR #1250"`, etc.).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub landed_label: String,
    /// True when finished on `main` and still waiting on a rebuild.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub awaiting_rebuild: bool,
    /// Q636 Option A: earlier matching item hint (`"14 Nov (W24)"`), "" for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub asked_before: String,
    /// Q636 Option A: linked user requests (`{done, total, rows: [{id, text, at, done}]}`), `null`
    /// when empty. Shown inside the expanded card.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub requests: Value,
    /// Q638 Option A: direct child items (`{done, total, rows: [{ref, title, status, statusLabel}]}`),
    /// `null` when none. Shown indented inside the expanded parent card.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub children: Value,
    /// Q637 Option A: true when a Live page was auto-surfaced into Pings without a pasted card.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unpasted_page: bool,
}

/// One answer on a card that asks the user something.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardAnswer {
    pub label: String,
    pub recommended: bool,
    /// The answer given for the card, here or by any client.
    pub picked: bool,
    /// The card is answered: every answer is shown but none can be clicked again.
    pub locked: bool,
    /// What a click sends (`coordinatorBoardAnswer`), `null` once the card is answered.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub command: Value,
    /// Its short description (`--answer-detail`), behind an "i" on the button; "" for none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

/// One group.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BoardGroup {
    /// `later`, `needs`, `blocked`, `moving`, `done` or `ideas`.
    pub id: String,
    pub title: String,
    pub count: usize,
    pub open: bool,
    pub rows: Vec<BoardRow>,
    /// "4 more" or "Show fewer" under the rows, "" for neither.
    pub more_label: String,
    /// Rows gxserver left out of the chat's copy, which `ghostex coordinator board` lists.
    pub not_shown: usize,
    /// Every row the chat has for the group, whatever its fold: one column of the columns view.
    pub column_rows: Vec<BoardRow>,
    /// The Inbox lists all of it (`work_panel::in_inbox`): the docked panel, whose top is the
    /// Inbox, leaves the group out.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub in_inbox: bool,
}

/// The `coordinatorBoard` document value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoordinatorBoard {
    /// The panel's name: "Work" when it lists the coordinator's work items
    /// (`extras::work_panel`), "Board" from a gxserver that sends only the board.
    #[serde(default)]
    pub title: String,
    pub groups: Vec<BoardGroup>,
    /// The Work panel's bottom fold, `{id, label, count, open, groups}` (`work_panel::AGENT_FOLD`),
    /// or `null` with nothing in it. A renderer from before it lists those groups by themselves.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub agent_fold: Value,
    /// "2 need you · 1 blocked · 4 in progress", the panel's header line.
    pub meta: String,
    /// The pill's coloured counts, in the order it shows them: needs, blocked, moving, each only
    /// when above zero.
    pub pill_counts: Vec<(String, usize)>,
    /// Nothing open and nothing done today.
    pub empty: bool,
    /// The row a board pill in the chat asked to see, `{key, seq}`, or `null`: the renderers open
    /// the board and scroll to the row `key` names each time `seq` changes (`show_item`).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub focus: Value,
    /// The tags a card's Tags list offers, the sidebar's own (gxserver's `tagOptions`).
    #[serde(default)]
    pub tag_options: Vec<BoardTagOption>,
    /// Every item on the board by its ref (`B4`) with its title now, the ones the folded and
    /// capped groups leave out too (gxserver's `items`): a board mention in a message
    /// ([`board_reference`]) reads the title from it, and draws dimmed when its ref is not in it.
    /// `None` when gxserver sends no index, which dims nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_titles: Option<std::collections::BTreeMap<String, String>>,
    /// The line at the top of the Work panel (`{text, byUser}`), `null` for none: what the
    /// session is about, rewritten with a click (`setWorkTopic`). Only on the Work panel.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub topic: Value,
    /// The panel lists an ordinary session's own items (`work_source::own_work`), not a
    /// coordinator's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own: bool,
    /// gxserver keeps a Topic for this panel (its work value carries `topic`, set or null), so
    /// the renderers offer it; a gxserver from before Topics sends none and gets no Topic line.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub topic_editable: bool,
}
