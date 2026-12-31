//! The main computer: the one computer every GBot lives and runs on. It is the primary computer
//! Settings > Sync picks (the user's only computer when there is one), so the pick holds on every
//! computer and phone. A New GBot asked for anywhere is made there; GBots on another computer move
//! there from a card in the GBots space; their workers (threads) still start on any computer.
//!
//! - [`status`]: which computer is the main one, and how many GBots each computer holds.
//! - [`ops`]: the `/api/gbots` ops (`main`, `mainPick`, `mainMove`, …) and New GBot on main.
//! - [`peer`]: what the user's other computers' gxservers ask this one (`/api/gbotsRemote`).
//! - [`job`]: the move the main computer runs; [`bundle`]: a GBot packed and unpacked.
//! - [`state`]: the cards' "Not now", the move, and the GBots leaving this computer.
//!
//! CDXC:GBots 2026-12-10 DECISION:
//! User: "i want gbots to all run on 1 machine please by default so user can configure that and run everything there (the user's main machine basically) ... gbots should be able to spin up workers on any machine tho ... if i change my main machine later we need to somehow have a transfer all bots to main machine user experience." On the Live page (Q1245 to Q1251, every recommended choice, "Build both steps now"): one Main computer, the Primary computer of Settings > Sync renamed, picked in Settings > Sync, from the GBots space's pill and on the phone; with one computer it is the main one, with several Ghostex asks once and suggests the one with the most GBots; when GBots live elsewhere a card asks before moving them; a GBot mid-reply finishes first (up to 10 minutes, then moves anyway); a computer that is off is waited for. A GBot moves with its record, memory, files, routines (paused while moving, so none runs twice), day watch, API keys, assignments and change journal; a name already taken becomes "<name> 2"; its chats on the computer it left close there and that computer keeps its old folder aside in `gbots/moved/`.

mod bundle;
mod job;
mod ops;
mod peer;
mod state;
mod status;

pub(crate) use job::resume as resume_move;
pub(crate) use ops::{
    create_on_main, handles, is_users_step, main_elsewhere, picked, run, REFUSAL,
};
pub(crate) use peer::run as run_peer;
