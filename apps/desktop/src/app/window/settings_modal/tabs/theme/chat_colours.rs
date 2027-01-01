//! The Chat colours group of the Themes page: Chat theme and a live chat preview. The chat's four
//! colour rows (Your messages, Chat box, Cards, Accent) open first under More theme colours in
//! Fine-tune colours (roles.rs `CHAT_COLOUR_ROWS`).
//!
//! CDXC:Theming 2026-11-18 DECISION:
//! User: "Ex i see chat bubble is this color but i can't change it in ui at all", then Q3980 "all": a Chat colours group high on the Interface page, led by Your messages with a See-through slider and a live preview, then Chat box, Cards and Accent. It sits right under Theme it in your words. "Show each thing once" keeps these four roles out of Theme colours below.
//!
//! CDXC:Theming 2026-12-05 DECISION:
//! User: "please hide these under more theme colors, they're advanced" (Your messages, Chat box, Cards and Accent). The four rows moved into More theme colours (Fine-tune colours, roles.rs), first in the fold, so they stay hidden until it is opened; Chat theme and the live preview stay here. Supersedes the four rows' place in this group from 2026-11-18; the rest of that decision holds.
//! SEE-ALSO: packages/settings-catalog/src/theme_roles.rs (the roles and the rest of the decision), roles.rs (the editor and the four rows).

use super::chat_preview::chat_colours_preview;
use super::customize::GroupBody;
use super::{ThemeCx, ThemeTab};
use ghostex_settings_catalog::theme_roles::THEME_ROLES_SETTING;
use gpui::{
    AnyElement, Context, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div,
    px,
};

impl ThemeTab {
    pub(super) fn chat_colours_section(
        &mut self,
        t: &ThemeCx,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<GroupBody> {
        // Chat theme leads the group (Q4153: "Chat colours: Chat theme, Chat colours preview, …").
        let chat_theme = self.appearance_override_row(t, "sessionChatTheme", window, cx);
        let p = t.p;
        let mut rows: Vec<AnyElement> = chat_theme.into_iter().collect();
        // The pop-up has the chat itself behind it, which changes with it.
        if t.visible(THEME_ROLES_SETTING) && !t.searching && !t.p.narrow {
            rows.push(
                div()
                    .w_full()
                    .px(px(20.0))
                    .py(px(14.0))
                    .child(chat_colours_preview(&p, &t.values))
                    .into_any_element(),
            );
        }
        GroupBody::of(
            t.visible(THEME_ROLES_SETTING).then(|| {
                SharedString::from(
                    "How the chat looks. Your messages, the box you type in, cards and the accent are in Fine-tune colours, under More theme colours.",
                )
            }),
            rows,
        )
    }
}
