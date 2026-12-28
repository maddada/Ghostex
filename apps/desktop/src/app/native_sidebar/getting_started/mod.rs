//! The Getting started card at the sidebar's bottom: the steps that show how Ghostex works best,
//! then one last row with Connect phone and Feedback or Bug.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User (Getting started page, Q3169 "One card"): the steps and the phone and feedback buttons are
//! one card, "it has to integrate with the phone and report bug thing with it not have both of
//! them just there". Its last row has "Connect phone" and "Feedback or Bug"; folded up it is one
//! line with the percent and two icons. It replaces the slim Connect a Phone and Report a bug or
//! feedback bars of 2026-12-06 and 2026-12-09. Six steps, then three more ("Going further"). With
//! the sidebar hidden the percent stays, as a ring at the rail's foot. Removing it asks first and
//! says what we recommend: a coordinator, the Inbox, Live pages all the time, no worry about single
//! workers, a strong model such as Sol or Opus.
//!
//! One card at a time shows open here: while a phone or star card is up (phone_card.rs,
//! github_star.rs), or the window is low, this one is a line until it is pressed.

mod card;
mod remove;
mod ring;
mod state;
mod steps;

pub(crate) use state::note_page_opened_from_inbox;
