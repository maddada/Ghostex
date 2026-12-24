//! A mentioned session's live extras and its hover card: for a session on another computer, that
//! computer's icon (before the agent's logo in a chat's soft chip), and the card hovering the pill
//! shows. No state dot (CDXC:SessionChat 2026-11-16 on `mention_card`). The rule
//! (which state, which computer counts as another, what the card says) is gx-chat-core's
//! `mention_card` (transcript/session_mentions.rs, where the user's decision lives); this file reads
//! it from the host's session list at draw time and gives it the chat's colours.
//!
//! SEE-ALSO: markdown_links.rs (the sent pill), composer_references.rs (the chat box pill),
//! inter_agent_message.rs (a message card's session name), coordinator_threads.rs (the Workers
//! rows), apps/mobile/app/src/chat/native/transcript/SessionPill.tsx (the phone).

use super::appearance::ChatAppearance;
use crate::app::window::native_modal_kit::ComputerGlyph;
use ghostex_gx_chat_core::transcript::session_mentions::{
    MENTION_CARD_HINT, MentionCard, mention_card, mention_card_meta,
};
use gpui::{AnyView, App, Hsla, Window, px};

/// One mark beside a pill's title: the icon of the computer its session is on, `plain` wide
/// without letters.
pub(super) struct PillMark {
    icon: ComputerGlyph,
    plain: f32,
    scale: f32,
    color: Hsla,
}

impl PillMark {
    /// How wide the mark is, with the zoom in it.
    pub(super) fn width(&self) -> f32 {
        self.icon.width(self.plain * self.scale, self.scale)
    }

    pub(super) fn into_link_mark(self) -> gpui_component::text::InlineLinkMark {
        use gpui_component::text::InlineLinkMark;
        let size = px(self.width());
        match self
            .icon
            .inline_letters(self.scale, super::fonts::CHAT_MONO)
        {
            Some(letters) => InlineLinkMark::LetteredIcon {
                path: self.icon.asset.into(),
                size,
                color: self.color,
                letters,
            },
            None => InlineLinkMark::Icon {
                path: self.icon.asset.into(),
                size,
                color: self.color,
            },
        }
    }

    pub(super) fn into_replacement_mark(self) -> gpui_component::input::InlineReplacementMark {
        use gpui_component::input::InlineReplacementMark;
        let size = px(self.width());
        match self
            .icon
            .inline_letters(self.scale, super::fonts::CHAT_MONO)
        {
            Some(letters) => InlineReplacementMark::LetteredIcon {
                path: self.icon.asset.into(),
                size,
                color: self.color,
                letters,
            },
            None => InlineReplacementMark::Icon {
                path: self.icon.asset.into(),
                size,
                color: self.color,
            },
        }
    }

    pub(super) fn element(self) -> gpui::AnyElement {
        self.icon.element_in(
            self.plain * self.scale,
            self.scale,
            self.color,
            super::fonts::CHAT_MONO,
        )
    }
}

/// The card for the session `global_ref` names, from the host's list now; `None` when the list
/// does not have it.
pub(super) fn card(global_ref: &str) -> Option<MentionCard> {
    let (_, sessions) = crate::app::gx_chat::session_directory::current();
    mention_card(
        &sessions,
        global_ref,
        &crate::app::gx_chat::session_directory::home_server(),
    )
}

/// The card for the session a message card's pill names (`session` with `serverId`, `projectId`
/// and `sessionId`). Project and session ids are only unique on one gxserver, so the server part
/// picks the computer; a card written before it carried one matches the ids alone.
pub(super) fn card_for(server_id: &str, project_id: &str, session_id: &str) -> Option<MentionCard> {
    if !server_id.is_empty() {
        return card(&format!("{server_id}:{project_id}:{session_id}"));
    }
    let (_, sessions) = crate::app::gx_chat::session_directory::current();
    let session = sessions
        .iter()
        .find(|session| session.project_id == project_id && session.session_id == session_id)?;
    card(&session.global_ref)
}

/// The marks beside a session's title: the computer icon for a session on another computer, and
/// nothing else (no state dot, CDXC:SessionChat 2026-11-16 on `mention_card` in gx-chat-core).
pub(super) fn marks(card: &MentionCard, p: &ChatAppearance) -> Vec<PillMark> {
    let s = p.scale;
    card.elsewhere
        .then(|| PillMark {
            // That computer's own icon (CDXC:SessionChat 2026-11-14 in session_directory.rs).
            icon: crate::app::gx_chat::session_directory::computer_icon(&card.server_id),
            plain: 11.0,
            scale: s,
            color: p.muted,
        })
        .into_iter()
        .collect()
}

/// The hover card's text: the title, then its state, agent, project and computer, then what a
/// click does.
pub(super) fn card_text(card: &MentionCard) -> String {
    format!(
        "{}\n{} \u{b7} {}\n{MENTION_CARD_HINT}",
        card.title,
        card.state,
        mention_card_meta(card)
    )
}

/// The hover card, the app's frosted card tooltip (the sidebar session tooltip's bubble).
pub(super) fn card_view(card: &MentionCard, window: &mut Window, cx: &mut App) -> AnyView {
    crate::app::native_sidebar::tooltips::sidebar_style_card_tooltip(
        card_text(card),
        0.0,
        0.0,
        window,
        cx,
    )
}

/// Answers the tooltip of a session pill in a message or in the chat box (both carry the session's
/// Global Ref as their tooltip text) with its hover card; anything else keeps its plain tooltip.
pub(crate) fn install(cx: &mut App) {
    gpui_component::tooltip::set_reference_cards(
        |text, window, cx| {
            ghostex_gx_chat_core::protocol::parse_global_session_ref(text.trim())?;
            let card = card(text)?;
            Some(card_view(&card, window, cx))
        },
        cx,
    );
}
