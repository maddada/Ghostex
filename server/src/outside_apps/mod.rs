//! Apps outside Ghostex (Grok Bot, Claude, ChatGPT and others) that may use it over MCP.
//!
//! CDXC:OutsideApps 2026-12-30 DECISION:
//! The user: an app may at most look, send messages and start chats; the way in is the built-in tunnel or the user's own address; for everyone, in 15.1. An app never approves a permission, a merge or a secret, lets nobody in, changes no settings, opens no files or terminal and closes no chats.
//!
//! Nothing opens the door yet: no route or setting calls it (W1467, waiting for the review).
#![allow(dead_code)]

mod apps;
mod door;
mod label;
mod oauth;
mod page;
mod sign_in;
mod store;
