//! What the Share window draws, from a [`ShareModel`] and nothing else, so the window preview draws
//! this same card (`bin/native_modal_demo/share_link_popover.rs`). A press comes back as a
//! [`ShareAct`].
//!
//! CDXC:Sharing 2027-01-01 DECISION:
//! User: "i like the idea to just have "share" and have all the share methods there in 1 modal", then picked "Pick where the link lives" from three layouts (Q4161): three places side by side, each with what it can't do said before the press, one button, and the ways without a link under a line. Of the account picker: "remove "new chats start on it" thingy it's useless in this context no need to say it". Of the icon: "different share icon, i like the 3 connected dots one". This replaces the Share link popover's switch "Keep a copy online" and the page menus' Share link, Export page, Export as PDF, Send to Claude and Import answers.
//! SEE-ALSO: apps/mobile/app/src/sharing/ShareLinkSheet.tsx (the same window on the phone).

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Rgba, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    div, px, svg,
};
use gpui_component::{h_flex, v_flex};

#[allow(unused_imports)]
use crate::app::window::native_modal_kit::*;

pub(crate) const SHARE_WIDTH: f32 = 396.0;
pub(crate) const ICON_SHARE: &str = "titlebar/share.svg";
const ICON_CLAUDE: &str = "agent-icons/claude.svg";

const EXPIRY_ITEMS: [ModalSegmentedItem; 4] = [
    expiry_item("1h"),
    expiry_item("24h"),
    expiry_item("7d"),
    expiry_item("Until stopped"),
];

const fn expiry_item(label: &'static str) -> ModalSegmentedItem {
    ModalSegmentedItem { icon: None, label }
}

const EARLIER_STAYS: &str = "The link still shows the earlier version.";

/// Where a page's link leads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    Computer,
    GitHub,
    Claude,
}

impl Place {
    /// Its name in the sharing settings (`place`).
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Computer => "computer",
            Self::GitHub => "github",
            Self::Claude => "claude",
        }
    }

    pub(crate) fn named(key: &str) -> Option<Self> {
        [Self::Computer, Self::GitHub, Self::Claude]
            .into_iter()
            .find(|place| place.key() == key)
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Computer => "This computer",
            Self::GitHub => "GitHub",
            Self::Claude => "claude.ai",
        }
    }

    fn when(self) -> &'static str {
        match self {
            Self::Computer => "While it's on",
            Self::GitHub | Self::Claude => "Any time",
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Self::Computer => "titlebar/device-desktop.svg",
            Self::GitHub => "titlebar/github-mark.svg",
            Self::Claude => ICON_CLAUDE,
        }
    }

    /// What a link there can and can't do, said before it is made.
    fn fact(self) -> &'static str {
        match self {
            Self::Computer => "Opens while this computer is on. Answers come back to the chat.",
            Self::GitHub => {
                "Opens any time. It sits in your public GitHub repository as a locked file that only the link opens. Answers come back to the chat."
            }
            Self::Claude => {
                "Opens any time, and nothing goes on GitHub. Unlisted: only people with the link find it. Answers don't come back by themselves."
            }
        }
    }
}

/// A Claude account a page can go to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClaudeAccount {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) plan: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct AccountPick {
    pub(crate) accounts: Vec<ClaudeAccount>,
    pub(crate) picked: usize,
    /// The other accounts show under the picked one.
    pub(crate) open: bool,
}

/// The link that is there, its address and code as Broadcast mode lets them show.
#[derive(Clone, Debug, Default)]
pub(crate) struct LinkShown {
    pub(crate) url: String,
    /// "Anyone with the link can open it".
    pub(crate) who: String,
    /// "Expires in 24 h".
    pub(crate) until: String,
    pub(crate) passcode: Option<String>,
    /// What else there is to say, and whether it is a problem.
    pub(crate) notes: Vec<(String, bool)>,
    /// It works right now.
    pub(crate) live: bool,
}

#[derive(Clone, Debug)]
pub(crate) enum ShareBody {
    Loading,
    /// Sharing is off in Settings.
    Off,
    /// The place can't be used here, and why.
    Unavailable(String),
    New {
        expiry: usize,
        passcode: bool,
        /// The link elsewhere this one takes the place of.
        replaces: Option<Place>,
        /// What else there is to say, and whether it is a problem.
        notes: Vec<(String, bool)>,
    },
    Link(LinkShown),
    ClaudeNew(AccountPick),
    /// Being made, or its newer version is.
    ClaudeMaking,
    ClaudePrivate {
        what: String,
        /// An earlier version is on claude.ai and stays there.
        earlier: bool,
    },
    ClaudeFailed {
        reason: String,
        sign_in: bool,
        earlier: bool,
        accounts: AccountPick,
    },
    /// On claude.ai, still for its owner alone.
    ClaudeOnlyYou {
        /// claude.ai is being asked whether that is still so.
        looking: bool,
        /// The link shows the page this one is a newer version of.
        older: bool,
    },
    ClaudeLink {
        link: LinkShown,
        account: Option<String>,
        older: bool,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ShareModel {
    pub(crate) title: String,
    pub(crate) place: Place,
    /// None for a local website, which only this computer can share.
    pub(crate) places: Vec<(Place, bool)>,
    pub(crate) body: ShareBody,
    pub(crate) error: Option<String>,
    /// A press is on its way.
    pub(crate) busy: bool,
    /// What was just copied: `link`, `code` or `reference`.
    pub(crate) copied: Option<&'static str>,
    /// The ways without a link, for a page.
    pub(crate) files: bool,
    /// The page is open, so it can be printed.
    pub(crate) pdf: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ShareAct {
    Close,
    Pick(Place),
    Expiry(usize),
    Passcode,
    TurnOn,
    Create,
    Stop,
    CopyLink,
    CopyCode,
    ToggleAccounts,
    PickAccount(usize),
    CancelClaude,
    PutAnyway,
    OpenClaude,
    LookAgain,
    SignIn,
    OpenAsChat,
    WebPage,
    Pdf,
    Reference,
    Import,
}

pub(crate) trait ShareView: Sized + 'static {
    fn act(&mut self, act: ShareAct, cx: &mut Context<Self>);
}

/// How the window around the card looks.
#[derive(Clone, Copy)]
pub(crate) struct ShareSurface {
    pub(crate) radius: f32,
    pub(crate) border: gpui::Hsla,
    pub(crate) fill: gpui::Hsla,
}

fn amber(p: &ModalPalette) -> Rgba {
    gpui::rgb(if p.light { 0xb45309 } else { 0xfbbf24 })
}

fn green(p: &ModalPalette) -> Rgba {
    gpui::rgb(if p.light { 0x168049 } else { 0x34d399 })
}

pub(crate) fn share_card<V: ShareView>(
    p: &ModalPalette,
    surface: ShareSurface,
    model: &ShareModel,
    cx: &mut Context<V>,
) -> Div {
    let card = v_flex()
        .font_family(MODAL_UI_FONT)
        .w_full()
        .p(px(16.0))
        .gap(px(14.0))
        .rounded(px(surface.radius))
        .border_1()
        .border_color(surface.border)
        .bg(surface.fill)
        .text_color(hsla(p.foreground))
        .child(header(p, model, cx));
    let places = (model.places.len() > 1).then(|| {
        v_flex()
            .w_full()
            .gap(px(7.0))
            .child(modal_section_title(
                p,
                "Get a link. Where should the page live?",
            ))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .children(model.places.iter().map(|(place, has_link)| {
                        place_card(p, *place, *has_link, *place == model.place, cx)
                    })),
            )
    });
    let error = model.error.as_ref().map(|error| notice(p, error, true));
    card.children(places)
        .children(error)
        .child(v_flex().w_full().gap(px(10.0)).children(body(p, model, cx)))
        .when(model.files, |card| card.child(without_a_link(p, model, cx)))
}

fn header<V: ShareView>(p: &ModalPalette, model: &ShareModel, cx: &mut Context<V>) -> Div {
    let (p, title) = (*p, model.title.clone());
    h_flex()
        .w_full()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex_shrink_0()
                .size(px(28.0))
                .rounded(px(UI_RADIUS_SMALL))
                .bg(hsla(p.raised))
                .flex()
                .items_center()
                .justify_center()
                .child(modal_icon(ICON_SHARE, 15.0, p.foreground)),
        )
        .child(
            v_flex()
                .min_w_0()
                .flex_1()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(ghostex_i18n::tr("Share")),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.0))
                        .text_color(hsla(p.muted))
                        .child(crate::app::screenshot_mode::masked_string(title)),
                ),
        )
        .child(
            pressable(
                div()
                    .flex_shrink_0()
                    .size(px(26.0))
                    .rounded(px(UI_RADIUS_SMALL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(modal_icon("titlebar/x.svg", 14.0, p.muted)),
                "share-popover-close",
                "Close",
                ShareAct::Close,
                cx,
            )
            .hover(move |style| style.bg(hsla(p.raised_hover))),
        )
}

/// Gives `element` its press and its name for a screen reader.
fn pressable<V: ShareView>(
    element: Div,
    id: &'static str,
    label: &'static str,
    act: ShareAct,
    cx: &mut Context<V>,
) -> Stateful<Div> {
    element
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| this.act(act.clone(), cx)))
}

fn place_card<V: ShareView>(
    p: &ModalPalette,
    place: Place,
    has_link: bool,
    picked: bool,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = *p;
    let id = match place {
        Place::Computer => "share-place-computer",
        Place::GitHub => "share-place-github",
        Place::Claude => "share-place-claude",
    };
    let icon = match place {
        // Claude's own colour, as everywhere in the app.
        Place::Claude => svg()
            .path(place.icon())
            .size(px(16.0))
            .text_color(gpui::rgb(0xd97757)),
        _ => modal_icon(place.icon(), 16.0, p.foreground),
    };
    pressable(
        v_flex()
            .flex_1()
            .min_w_0()
            .px(px(10.0))
            .py(px(9.0))
            .gap(px(3.0))
            .rounded(px(UI_RADIUS_SMALL))
            .border_1()
            .border_color(if picked {
                hsla(p.foreground).opacity(0.75)
            } else {
                hsla(p.hairline)
            })
            .when(picked, |card| card.bg(hsla(p.card_picked_fill())))
            .child(
                h_flex()
                    .w_full()
                    .justify_between()
                    .items_center()
                    .child(icon)
                    .when(has_link, |row| {
                        row.child(
                            div()
                                .size(px(7.0))
                                .rounded_full()
                                .bg(gpui::Hsla::from(green(&p))),
                        )
                    }),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(ghostex_i18n::tr(place.label())),
            )
            .child(
                div()
                    .truncate()
                    .text_size(px(11.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(place.when())),
            ),
        id,
        place.label(),
        ShareAct::Pick(place),
        cx,
    )
    .aria_selected(picked)
    .when(!picked, |card| {
        card.hover(move |style| style.bg(hsla(p.raised_hover)))
    })
    .into_any_element()
}

/// A short text in a box of its own.
fn notice(p: &ModalPalette, text: &str, wrong: bool) -> AnyElement {
    modal_panel(p)
        .px(px(11.0))
        .py(px(9.0))
        .child(if wrong {
            modal_error(p, text.to_string())
        } else {
            modal_hint(p, text.to_string()).into_any_element()
        })
        .into_any_element()
}

fn titled_notice(p: &ModalPalette, title: &'static str, text: String) -> AnyElement {
    modal_panel(p)
        .px(px(11.0))
        .py(px(9.0))
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::SEMIBOLD)
                .child(ghostex_i18n::tr(title)),
        )
        .child(modal_hint(p, text))
        .into_any_element()
}

fn button<V: ShareView>(
    p: &ModalPalette,
    id: &'static str,
    label: &'static str,
    tone: ModalButtonTone,
    act: ShareAct,
    cx: &mut Context<V>,
) -> AnyElement {
    modal_natural_action_button(
        p,
        id,
        label,
        tone,
        move |this: &mut V, _, cx| this.act(act.clone(), cx),
        cx,
    )
}

/// The one button that makes the link, as wide as the window.
fn main_button<V: ShareView>(
    p: &ModalPalette,
    id: &'static str,
    label: &'static str,
    busy: bool,
    act: ShareAct,
    cx: &mut Context<V>,
) -> AnyElement {
    h_flex()
        .w_full()
        .child(modal_action_button(
            p,
            id,
            label,
            busy.then(|| modal_spinner(p.primary_button_text())),
            ModalButtonTone::Primary,
            busy,
            move |this: &mut V, _, cx| this.act(act.clone(), cx),
            cx,
        ))
        .into_any_element()
}

/// A button without a fill, for what is rarely wanted.
fn quiet_button<V: ShareView>(
    p: &ModalPalette,
    id: &'static str,
    icon: Option<&'static str>,
    label: &'static str,
    act: ShareAct,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = *p;
    pressable(
        h_flex()
            .h(px(MODAL_CONTROL_HEIGHT))
            .px(px(8.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(UI_RADIUS_SMALL))
            .text_size(px(12.5))
            .text_color(hsla(p.muted))
            .children(icon.map(|icon| modal_icon(icon, 14.0, p.muted)))
            .child(ghostex_i18n::tr(label)),
        id,
        label,
        act,
        cx,
    )
    .hover(move |style| style.bg(hsla(p.raised_hover)))
    .into_any_element()
}

fn row(children: Vec<AnyElement>) -> AnyElement {
    h_flex()
        .w_full()
        .flex_wrap()
        .gap(px(8.0))
        .items_center()
        .children(children)
        .into_any_element()
}

fn body<V: ShareView>(
    p: &ModalPalette,
    model: &ShareModel,
    cx: &mut Context<V>,
) -> Vec<AnyElement> {
    use ModalButtonTone::{Neutral, Primary};
    let fact = || match model.files {
        true => modal_hint(p, model.place.fact()).into_any_element(),
        false => modal_hint(
            p,
            "Anyone with the link can reach this website while this computer is on.",
        )
        .into_any_element(),
    };
    match &model.body {
        ShareBody::Loading => {
            vec![
                modal_hint(p, "Checking sharing status…")
                    .py(px(10.0))
                    .into_any_element(),
            ]
        }
        ShareBody::Off => vec![
            NoticeCard::new(
                "share-popover-sharing-off",
                "titlebar/world.svg",
                "Sharing is off",
            )
            .body("Turn it on to make public links from this computer.")
            .action(
                NoticeAction::primary(
                    "Turn on Sharing",
                    bind_press(cx, |this: &mut V, _, cx| this.act(ShareAct::TurnOn, cx)),
                )
                .busy(model.busy),
            )
            .render(&NoticeColors::modal(p))
            .into_any_element(),
        ],
        ShareBody::Unavailable(reason) => vec![fact(), notice(p, reason, false)],
        ShareBody::New {
            expiry,
            passcode,
            replaces,
            notes,
        } => {
            let mut parts = vec![fact()];
            parts.extend(notes.iter().map(|(text, wrong)| note(p, text, *wrong)));
            parts.push(
                v_flex()
                    .w_full()
                    .gap(px(6.0))
                    .child(modal_section_title(p, "Link expires"))
                    .child(modal_segmented_control(
                        p,
                        "share-popover-expiry",
                        &EXPIRY_ITEMS,
                        *expiry,
                        |this: &mut V, index, _, cx| this.act(ShareAct::Expiry(index), cx),
                        cx,
                    ))
                    .into_any_element(),
            );
            parts.push(passcode_row(p, *passcode, model.busy, cx));
            parts.extend(replaces.map(|place| {
                modal_hint(
                    p,
                    format!(
                        "The link from {} stops working then.",
                        match place {
                            Place::Computer => "this computer",
                            other => other.label(),
                        }
                    ),
                )
                .into_any_element()
            }));
            parts.push(main_button(
                p,
                "share-popover-create",
                if model.busy {
                    "Creating link…"
                } else {
                    "Create link"
                },
                model.busy,
                ShareAct::Create,
                cx,
            ));
            parts
        }
        ShareBody::Link(link) => {
            let mut parts = link_parts(p, link, model.copied, cx);
            parts.push(row(vec![button(
                p,
                "share-popover-stop",
                if model.busy {
                    "Stopping…"
                } else {
                    "Stop sharing"
                },
                Neutral,
                ShareAct::Stop,
                cx,
            )]));
            parts
        }
        ShareBody::ClaudeNew(accounts) => {
            let mut parts = vec![fact()];
            parts.push(account_picker(p, accounts, cx));
            parts.push(main_button(
                p,
                "share-claude-create",
                "Create link",
                model.busy,
                ShareAct::Create,
                cx,
            ));
            parts
        }
        ShareBody::ClaudeMaking => vec![
            h_flex()
                .gap(px(8.0))
                .items_center()
                .text_size(px(13.0))
                .child(modal_spinner(p.foreground))
                .child(ghostex_i18n::tr("Putting the page on claude.ai…"))
                .into_any_element(),
            modal_hint(p, "Usually 10 to 20 seconds. You can close this window.")
                .into_any_element(),
            row(vec![button(
                p,
                "share-claude-cancel",
                "Cancel",
                Neutral,
                ShareAct::CancelClaude,
                cx,
            )]),
        ],
        ShareBody::ClaudePrivate { what, earlier } => vec![
            titled_notice(
                p,
                "The page shows something private",
                format!(
                    "{} {}",
                    ended(what),
                    if *earlier {
                        EARLIER_STAYS
                    } else {
                        "Nothing is online yet."
                    }
                ),
            ),
            row(vec![
                button(
                    p,
                    "share-claude-anyway",
                    "Put it online anyway",
                    Neutral,
                    ShareAct::PutAnyway,
                    cx,
                ),
                button(
                    p,
                    "share-claude-cancel",
                    "Cancel",
                    Primary,
                    ShareAct::CancelClaude,
                    cx,
                ),
            ]),
        ],
        ShareBody::ClaudeFailed {
            reason,
            sign_in,
            earlier,
            accounts,
        } => {
            let mut buttons = Vec::new();
            if *sign_in {
                buttons.push(button(
                    p,
                    "share-claude-sign-in",
                    "Sign in",
                    Neutral,
                    ShareAct::SignIn,
                    cx,
                ));
            }
            buttons.push(button(
                p,
                "share-claude-again",
                "Try again",
                Primary,
                ShareAct::Create,
                cx,
            ));
            buttons.push(div().flex_1().into_any_element());
            buttons.push(quiet_button(
                p,
                "share-claude-chat",
                None,
                "Open as a chat",
                ShareAct::OpenAsChat,
                cx,
            ));
            vec![
                notice(
                    p,
                    &format!(
                        "{} {}",
                        ended(reason),
                        if *earlier {
                            EARLIER_STAYS
                        } else {
                            "Nothing was put online."
                        }
                    ),
                    true,
                ),
                account_picker(p, accounts, cx),
                row(buttons),
            ]
        }
        ShareBody::ClaudeOnlyYou { looking, older } => vec![
            titled_notice(
                p,
                "Only you can open it so far",
                format!(
                    "On claude.ai, press Share and let anyone with the link in. Only you can do that.{}{}",
                    if *older { " " } else { "" },
                    if *older { EARLIER_STAYS } else { "" },
                ),
            ),
            h_flex()
                .w_full()
                .gap(px(8.0))
                .child(div().flex_1().child(main_button(
                    p,
                    "share-claude-open",
                    "Open claude.ai",
                    false,
                    ShareAct::OpenClaude,
                    cx,
                )))
                .child(button(
                    p,
                    "share-claude-look",
                    if *looking {
                        "Checking…"
                    } else {
                        "Check again"
                    },
                    Neutral,
                    ShareAct::LookAgain,
                    cx,
                ))
                .into_any_element(),
            row(vec![
                button(
                    p,
                    "share-claude-update",
                    "Update, same link",
                    Neutral,
                    ShareAct::Create,
                    cx,
                ),
                quiet_button(
                    p,
                    "share-claude-copy-anyway",
                    None,
                    if model.copied == Some("link") {
                        "Link copied"
                    } else {
                        "Copy the link anyway"
                    },
                    ShareAct::CopyLink,
                    cx,
                ),
            ]),
        ],
        ShareBody::ClaudeLink {
            link,
            account,
            older,
        } => {
            let mut parts = link_parts(p, link, model.copied, cx);
            if *older {
                parts.push(modal_hint(p, EARLIER_STAYS.to_string()).into_any_element());
            }
            parts.push(row(vec![
                button(
                    p,
                    "share-claude-update",
                    "Update, same link",
                    Neutral,
                    ShareAct::Create,
                    cx,
                ),
                quiet_button(
                    p,
                    "share-claude-manage",
                    None,
                    "Manage on claude.ai",
                    ShareAct::OpenClaude,
                    cx,
                ),
            ]));
            let whose = match account {
                Some(account) => format!("In {account}'s Claude account. "),
                None => String::new(),
            };
            parts.push(
                modal_hint(p, format!("{whose}Answers don't come back by themselves."))
                    .into_any_element(),
            );
            parts
        }
    }
}

/// `reason` with a full stop.
fn ended(reason: &str) -> String {
    let reason = reason.trim();
    match reason.ends_with(['.', '!', '?', '…']) {
        true => reason.to_string(),
        false => format!("{reason}."),
    }
}

fn note(p: &ModalPalette, text: &str, wrong: bool) -> AnyElement {
    modal_hint(p, text.to_string())
        .when(wrong, |this| this.text_color(amber(p)))
        .into_any_element()
}

fn passcode_row<V: ShareView>(
    p: &ModalPalette,
    on: bool,
    busy: bool,
    cx: &mut Context<V>,
) -> AnyElement {
    modal_panel(p)
        .child(
            modal_panel_row(
                p,
                "Require passcode",
                None::<SharedString>,
                modal_switch(p, on, busy),
                false,
            )
            .id("share-popover-passcode-row")
            .switch_row_press(
                p.raised_hover,
                busy,
                RowToggle {
                    press: bind_press(cx, |this: &mut V, _, cx| {
                        this.act(ShareAct::Passcode, cx);
                    }),
                    switch: Some(RowSwitchA11y {
                        label: SharedString::from("Require passcode"),
                        checked: on,
                        accessibility_id: Some(SharedString::from("share-popover-passcode")),
                    }),
                },
            ),
        )
        .into_any_element()
}

/// The link, who can open it, and its passcode.
fn link_parts<V: ShareView>(
    p: &ModalPalette,
    link: &LinkShown,
    copied: Option<&'static str>,
    cx: &mut Context<V>,
) -> Vec<AnyElement> {
    let (p, link_copied) = (*p, copied == Some("link"));
    let mark = if link.live {
        modal_icon("titlebar/check.svg", 14.0, green(&p))
    } else {
        modal_icon("titlebar/world.svg", 14.0, amber(&p))
    };
    let fills = p.primary_button_fills();
    let mut parts = vec![
        h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(mark)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(13.0))
                    .child(ghostex_i18n::tr(&link.who).to_string()),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr(&link.until).to_string()),
            )
            .into_any_element(),
        h_flex()
            .w_full()
            .gap(px(8.0))
            .items_center()
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(px(MODAL_CONTROL_HEIGHT))
                    .px(px(10.0))
                    .rounded(px(UI_RADIUS_SMALL))
                    .bg(hsla(p.raised))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(MODAL_MONO_FONT)
                            .text_size(px(12.0))
                            .child(link.url.trim_start_matches("https://").to_string()),
                    ),
            )
            .child(
                pressable(
                    h_flex()
                        .flex_shrink_0()
                        .h(px(MODAL_CONTROL_HEIGHT))
                        .px(px(12.0))
                        .gap(px(5.0))
                        .items_center()
                        .rounded(px(UI_RADIUS_SMALL))
                        .bg(hsla(fills.rest))
                        .text_color(hsla(p.primary_button_text()))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .child(modal_icon(
                            if link_copied {
                                "titlebar/check.svg"
                            } else {
                                "titlebar/copy.svg"
                            },
                            13.0,
                            p.primary_button_text(),
                        ))
                        .child(ghostex_i18n::tr(if link_copied {
                            "Link copied"
                        } else {
                            "Copy link"
                        })),
                    "share-popover-copy-link",
                    "Copy link",
                    ShareAct::CopyLink,
                    cx,
                )
                .hover(move |style| style.bg(hsla(fills.hover)))
                .active(move |style| style.bg(hsla(fills.pressed))),
            )
            .into_any_element(),
    ];
    parts.extend(link.passcode.as_ref().map(|code| {
        modal_panel(&p)
            .child(modal_panel_row(
                &p,
                format!("Passcode {code}"),
                None::<SharedString>,
                button(
                    &p,
                    "share-popover-copy-code",
                    if copied == Some("code") {
                        "Copied"
                    } else {
                        "Copy"
                    },
                    ModalButtonTone::Neutral,
                    ShareAct::CopyCode,
                    cx,
                ),
                false,
            ))
            .into_any_element()
    }));
    parts.extend(
        link.notes
            .iter()
            .map(|(text, wrong)| note(&p, text, *wrong)),
    );
    parts
}

/// The Claude account the page goes to; a press shows the others under it.
fn account_picker<V: ShareView>(
    p: &ModalPalette,
    pick: &AccountPick,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = *p;
    let several = pick.accounts.len() > 1;
    let words = |account: &ClaudeAccount| {
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(px(9.0))
            .items_center()
            .child(
                svg()
                    .path(ICON_CLAUDE)
                    .flex_shrink_0()
                    .size(px(15.0))
                    .text_color(gpui::rgb(0xd97757)),
            )
            .child(div().min_w_0().truncate().text_size(px(13.0)).child(
                crate::app::screenshot_mode::masked_string(account.name.clone()),
            ))
            .children(account.plan.clone().map(|plan| {
                div()
                    .flex_shrink_0()
                    .text_size(px(12.0))
                    .text_color(hsla(p.muted))
                    .child(plan)
            }))
    };
    let line = || {
        h_flex()
            .w_full()
            .h(px(36.0))
            .px(px(12.0))
            .gap(px(8.0))
            .items_center()
    };
    let mut panel = modal_panel(&p);
    if let Some(account) = pick.accounts.get(pick.picked) {
        panel = panel.child(match several {
            false => line().child(words(account)).into_any_element(),
            true => pressable(
                line()
                    .child(words(account))
                    .child(modal_icon(ICON_SELECTOR, 14.0, p.muted)),
                "share-claude-account",
                "Claude account",
                ShareAct::ToggleAccounts,
                cx,
            )
            .hover(move |style| style.bg(hsla(p.raised_hover)))
            .into_any_element(),
        });
    }
    if pick.open && several {
        for (index, account) in pick.accounts.iter().enumerate() {
            if index == pick.picked {
                continue;
            }
            panel = panel.child(
                line()
                    .border_t_1()
                    .border_color(hsla(p.hairline))
                    .child(words(account))
                    .id(("share-claude-account-row", index))
                    .role(gpui::Role::Button)
                    .aria_label(SharedString::from(account.name.clone()))
                    .cursor_pointer()
                    .hover(move |style| style.bg(hsla(p.raised_hover)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.act(ShareAct::PickAccount(index), cx);
                    })),
            );
        }
    }
    v_flex()
        .w_full()
        .gap(px(6.0))
        .child(modal_section_title(&p, "Claude account"))
        .child(panel)
        .into_any_element()
}

/// The page as a file or for an agent, and the way back for answers given in a file.
fn without_a_link<V: ShareView>(
    p: &ModalPalette,
    model: &ShareModel,
    cx: &mut Context<V>,
) -> AnyElement {
    let p = *p;
    let way = |id, icon, label: &'static str, act, cx: &mut Context<V>| {
        pressable(
            h_flex()
                .flex_1()
                .h(px(MODAL_CONTROL_HEIGHT))
                .gap(px(6.0))
                .items_center()
                .justify_center()
                .rounded(px(UI_RADIUS_SMALL))
                .bg(hsla(p.raised))
                .text_size(px(12.5))
                .child(modal_icon(icon, 14.0, p.foreground))
                .child(ghostex_i18n::tr(label)),
            id,
            label,
            act,
            cx,
        )
        .hover(move |style| style.bg(hsla(p.raised_hover)))
        .into_any_element()
    };
    let reference = match model.copied {
        Some("reference") => "Copied",
        _ => "For an agent",
    };
    let mut ways = vec![way(
        "share-web-page",
        "titlebar/file-type-html.svg",
        "Web page",
        ShareAct::WebPage,
        cx,
    )];
    if model.pdf {
        ways.push(way(
            "share-pdf",
            "titlebar/file-text.svg",
            "PDF",
            ShareAct::Pdf,
            cx,
        ));
    }
    ways.push(way(
        "share-reference",
        "titlebar/robot.svg",
        reference,
        ShareAct::Reference,
        cx,
    ));
    v_flex()
        .w_full()
        .gap(px(7.0))
        .pt(px(12.0))
        .border_t_1()
        .border_color(hsla(p.hairline))
        .child(modal_section_title(&p, "Or without a link"))
        .child(h_flex().w_full().gap(px(8.0)).children(ways))
        .child(h_flex().child(quiet_button(
            &p,
            "share-import",
            Some("titlebar/file-up.svg"),
            "Import answers from a file",
            ShareAct::Import,
            cx,
        )))
        .into_any_element()
}
