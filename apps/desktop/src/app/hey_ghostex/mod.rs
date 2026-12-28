//! Hey Ghostex: say the name from any app, talk, point at what you mean, say "over" or stop. It goes to
//! the right chat with pictures of what was pointed at, without opening Ghostex.
//!
//! - `listening.rs`: the microphone that waits for the name (packages/hey-ghostex hears it).
//! - `flow.rs`: what happens from the name to the end; `state.rs` what it keeps meanwhile.
//! - `screens.rs`, `floating.rs`: the monitors, and opening a window over other apps.
//! - `app_windows.rs`: the windows of the apps on them, and how much of them a picture shows.
//! - `pen.rs`: the pictures of the screens the user draws on; `drawing.rs` the arrows, lines, boxes
//!   and areas and which picture each is on; `picture.rs` makes those pictures, `early.rs` takes in
//!   what is drawn before the pen is there, and `said.rs` finds the word each drawing belongs to.
//! - `card_scene.rs`: what the card shows for where the talk is; `card.rs` draws it with the springs
//!   that carry it from one to the next (`card_motion.rs`), `card_words.rs` the words and
//!   `card_list.rs` the chats to pick from; `card_window.rs` is its window.
//! - `tab.rs`: the pill at the screen's edge that shows it is listening, drawn by `tab_look.rs`;
//!   `rail.rs` turns Hey Ghostex on and off with one click.
//! - `send.rs`: which chat (gxserver's `/api/heyGhostexPick`), the time to undo it, and the
//!   message; `chats.rs` has every chat there is, and `back.rs` undoes, brings back and moves.
//! - `shortcut.rs`: the key that opens the card from any app, and `typing.rs` the card to type in.
//! - `setup.rs`: hearing the user say the name three times.
//!
//! CDXC:HeyGhostex 2026-12-24 DECISION: User: "When I say "Hey Ghostex" and then speak, I should see a thing where I can annotate on the screen so I can circle certain things ... when I finish speaking and say "over" at the end, if "over" is the last word and then I pause for 3 seconds or a few seconds, we send it directly to Ghostex", with "screenshots of every part that I circled on the screen". The pause is two seconds since 2026-12-26 (`state::OVER_PAUSE`). Since 2026-12-28 a longer pause ends it without "over" (packages/hey-ghostex/src/by_itself.rs). Picked on the Live page: the pen is on right away (Q2473; the tools of `drawing.rs` since 2026-12-26) and the sign that it listens is a tab at the screen's edge (Q2474).
//!
//! CDXC:HeyGhostex 2026-12-24 WHY: it is off until the user turns it on, and nothing is kept, sent or written down before the name was heard: a microphone that is always open has to be something the user chose and can see.
//!
//! SEE-ALSO: server/src/voice_agent/hey_ghostex.rs.

mod app_windows;
mod back;
mod card;
mod card_list;
mod card_motion;
mod card_scene;
mod card_window;
mod card_words;
mod chats;
mod drawing;
mod early;
pub(crate) mod floating;
mod flow;
mod front_window;
mod listening;
mod pen;
mod picture;
pub(crate) mod rail;
mod said;
mod saved;
mod screens;
mod send;
pub(crate) mod setup;
pub(crate) mod shortcut;
mod state;
mod tab;
mod tab_look;
mod typing;

pub(crate) use state::HeyGhostex;
