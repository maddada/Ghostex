//! Settings > Devices > Your devices, all but the map and the computers: the pairing that has to be
//! done again and the phones that wait (above the computers), the phones and this computer's screen
//! (below them), and the window of the computer you're on. The app draws the page
//! (native_sidebar/device_checks.rs) and asks this view for those parts; the browser and the
//! preview program draw the whole page here, with the saved computers as its list.
//!
//! CDXC:Settings 2026-12-28 DECISION: User (Q1-Q5 on the Devices layout page): one list of your devices instead of seven pages; the headings are "Your computers" and "Your phones" (this replaces "Phones and computers that can reach this machine" of 2026-11-10); the map stays on top of the list; whether agents may use a computer is a switch in that computer's window, and its row says "Agents off" when it is off; and one Remove ends everything between the two and lists what stops (it replaces removing a pairing, a saved connection and an agent connection each on its own).
use super::super::super::super::native_modal_kit::*;
use super::super::super::fields::steady::{keep_answer, last_answer};
use super::super::super::fields::{
    ButtonSize, ButtonVariant, Off, card_inset, settings_button_sized, settings_dialog_surface,
};
use super::super::super::model::SettingsTabId;
use super::machine_dialog_list::{dialog_header, list_group, list_row, list_switch_row};
use super::model::{PairedDevice, is_phone_platform};
use super::server_links::{LinkRow, rows_to_keep};
use super::style::*;
use super::{RemoteTab, SECTION_GAP, machines, pair_again, paired_devices, remote_screen};
use crate::app::helpers::titlebar_active_text_color;
use ghostex_gx_protocol::remote_screen::{RemoteScreenMicDriver, RemoteScreenStatus};
use gpui::{
    AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, Window, div, px,
};
use gpui_component::{h_flex, v_flex};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// This page's name for the answers it remembers.
const PAGE: &str = "devices";

/// Whether agents may use a computer, as the user's group of computers has it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct AgentsSwitch {
    pub(crate) on: bool,
    /// It can't be changed from here.
    pub(crate) locked: bool,
    /// It isn't certain which computer of the group this is, so nothing is switched from here.
    pub(crate) unsure: bool,
}

/// "Fall back to Easy Connect", for all of the user's computers.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct EasyFallback {
    pub(crate) on: bool,
    pub(crate) locked: bool,
    /// What went wrong with the last change.
    pub(crate) error: String,
}

/// What the page asks this computer for, and draws from the last time until it answers.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Answer {
    Paired,
    Access,
    Screen,
    Microphone,
    Links,
}

type SetAgents = Rc<dyn Fn(String, bool, &mut App)>;
type SetFallback = Rc<dyn Fn(bool, &mut App)>;

/// What only the app knows of the computers, handed in before each drawing.
#[derive(Clone, Default)]
pub(crate) struct FromApp {
    /// The saved computers connected now.
    pub(crate) connected: HashSet<String>,
    /// By saved computer, this one under its own id.
    pub(crate) agents: HashMap<String, AgentsSwitch>,
    pub(crate) set_agents: Option<SetAgents>,
    /// `None` while there is only one computer.
    pub(crate) fallback: Option<EasyFallback>,
    pub(crate) set_fallback: Option<SetFallback>,
    /// The app still reads the group of computers, so it may bring `fallback` in a moment.
    pub(crate) waits: bool,
}

/// The parts of Your devices this view draws for the app.
#[derive(Default)]
pub(crate) struct YourDevices {
    /// What needs the user, over the computers.
    pub(crate) above: Vec<AnyElement>,
    pub(crate) below: Vec<AnyElement>,
    /// Windows over the page.
    pub(crate) dialogs: Vec<AnyElement>,
}

/// A computer that can open this one: its pairing here.
#[derive(Clone)]
pub(crate) struct LetIn {
    pub(crate) device: String,
    pub(crate) name: String,
    /// The name as it may be shown (Broadcast mode).
    pub(crate) shown: String,
    /// Its gxserver, where that is certain: never told by its name.
    pub(crate) server: Option<String>,
    /// The id of the key it pairs with, by which the app can be certain too.
    pub(crate) key: Option<String>,
    /// Paired before 11.0.1: it can't connect until it is paired again.
    pub(crate) legacy: bool,
}

impl RemoteTab {
    pub(crate) fn take_from_app(&mut self, from_app: FromApp, cx: &mut Context<Self>) {
        // One that connected while the page is open: its name and icon can be changed from now on.
        if self.was_active && from_app.connected != self.from_app.connected {
            self.request_computer_icons(cx);
        }
        self.computer_icons
            .connected
            .clone_from(&from_app.connected);
        self.from_app = from_app;
    }

    /// Whether this computer answered it since the page opened. Until then nothing that is drawn of
    /// it can be pressed.
    pub(super) fn is_fresh(&self, answer: Answer) -> bool {
        self.fresh.contains(&answer)
    }

    /// Whether what is drawn of it is off, until [`Self::is_fresh`].
    pub(super) fn waits_for(&self, answer: Answer, cx: &App) -> Off {
        let failed = self.unread.contains(&answer);
        self.wait.off(self.is_fresh(answer), failed, cx)
    }

    /// The same for what Easy Connect's own answer allows.
    pub(super) fn waits_for_easy_connect(&self, cx: &App) -> Off {
        let failed = self.request_error.is_some();
        self.wait.off(self.easy_connect.is_some(), failed, cx)
    }

    pub(super) fn answered(&mut self, answer: Answer) {
        self.fresh.insert(answer);
    }

    pub(super) fn set_paired_devices(&mut self, devices: Vec<PairedDevice>) {
        self.paired_devices = Some(devices);
        self.answered(Answer::Paired);
    }

    /// A read failed while the page draws `answer` from the last time: says so once, over the
    /// window. Without anything to draw, or under Ways to connect, the page says it in its place.
    pub(super) fn say_it_is_old(&mut self, answer: Answer, error: &str, cx: &mut Context<Self>) {
        let drawn = match answer {
            Answer::Paired => self.paired_devices.is_some(),
            Answer::Screen => {
                self.page == SettingsTabId::DevicesScreen && self.remote_screen.status.is_some()
            }
            _ => false,
        };
        if !drawn
            || self.is_fresh(answer)
            || self.page == SettingsTabId::DevicesPairing
            || std::mem::replace(&mut self.said_old, true)
        {
            return;
        }
        let title = ghostex_i18n::tr("Can’t check right now");
        self.store
            .update(cx, |store, cx| store.toast("error", title, error, cx));
    }

    /// [`Self::computers_let_in`] as this computer said it since the page opened, for a question
    /// about what stops.
    pub(crate) fn computers_let_in_now(&self) -> Option<Vec<LetIn>> {
        self.computers_let_in()
            .filter(|_| self.is_fresh(Answer::Paired))
    }

    /// The computers that can open this one, for the app's list. `None` until they are known.
    pub(crate) fn computers_let_in(&self) -> Option<Vec<LetIn>> {
        let devices = self.paired_devices.as_ref()?;
        Some(
            devices
                .iter()
                .enumerate()
                .filter(|(_, device)| !is_phone_platform(&device.platform))
                .map(|(index, device)| LetIn {
                    device: device.id.clone(),
                    name: device.name.clone(),
                    shown: paired_devices::shown_device_name(
                        &device.name,
                        &device.platform,
                        Some(index),
                    ),
                    server: device.server_id.clone(),
                    key: device.key_id.clone(),
                    legacy: device.legacy,
                })
                .collect(),
        )
    }

    /// The paired devices as `/api/removePairedDevice` answered them to the app.
    pub(crate) fn paired_devices_answered(
        &mut self,
        answer: &serde_json::Value,
        cx: &mut Context<Self>,
    ) {
        if let Ok(devices) = super::model::read_paired_devices_result(answer) {
            self.set_paired_devices(devices);
            cx.notify();
        }
    }

    /// Goes to what another link names while the page is open already.
    pub(crate) fn follow(
        &mut self,
        section: Option<String>,
        machine: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.followed = Some((section, machine));
        self.targeted_section = None;
        self.targeted_machine = None;
        cx.notify();
    }

    /// Opens the window of saved computer `id`, or of the one you're on.
    pub(crate) fn open_computer(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if id == ghostex_gx_core::LOCAL_MACHINE_ID || self.this_computer.contains(id) {
            self.this_computer_open = true;
            cx.notify();
            return;
        }
        let saved = self
            .remote_machines(cx)
            .into_iter()
            .find(|machine| machine["id"].as_str() == Some(id));
        if let Some(machine) = saved {
            self.open_machine_dialog(Some(&machine), window, cx);
        }
    }

    pub(crate) fn your_devices(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> YourDevices {
        self.apply_deep_links(window, cx);
        let windows = self.tokens(cx);
        // The app draws the rows above these, so both have its colours.
        let ink = titlebar_active_text_color();
        let t = RemoteTokens {
            foreground: ink.into(),
            muted: ink.opacity(0.72).into(),
            ..windows
        };
        let rpc = self.rpc_available(cx);
        let mut parts = YourDevices::default();
        let (above, rest) = self.what_needs_you(&t, rpc, cx);
        parts.above = above;
        // The browser has no list of its own, and changes no saved computer.
        if cfg!(ghostex_web) {
            parts.below.push(machines::machines_section(self, &t, cx));
            parts.below.push(
                detail(
                    &t,
                    "Your computers are saved in the Ghostex app. Add, change or remove them there, in Settings → Devices.",
                    true,
                )
                .into_any_element(),
            );
        }
        parts
            .below
            .extend(self.parts_below(&t, rpc, rest, cfg!(ghostex_web), cx));
        parts.dialogs.extend(self.dialogs(&windows, window, cx));
        parts
    }

    /// Every window this view can have open over the page.
    pub(super) fn dialogs(
        &mut self,
        t: &RemoteTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut dialogs = Vec::new();
        dialogs.extend(machines::machine_dialog(self, t, window, cx));
        dialogs.extend(self.this_computer_dialog(t, window, cx));
        dialogs.extend(super::easy_connect::qr_preview_dialog(self, t, window, cx));
        #[cfg(not(ghostex_web))]
        dialogs.extend(super::remote_screen_keys::screen_keys_dialog(
            self, window, cx,
        ));
        dialogs
    }

    /// The whole page where nothing else draws it (the preview program).
    pub(super) fn whole_page(
        &mut self,
        t: &RemoteTokens,
        rpc: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (above, rest) = self.what_needs_you(t, rpc, cx);
        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(SECTION_GAP))
            .children(above)
            .child(machines::machines_section(self, t, cx))
            .children(self.parts_below(t, rpc, rest, true, cx))
            .into_any_element()
    }

    /// What needs the user: what stands on top of the page, and the rest with its names. Only what
    /// was known at the first drawing is on top, because later it would push the page down.
    fn what_needs_you(
        &mut self,
        t: &RemoteTokens,
        rpc: bool,
        cx: &mut Context<Self>,
    ) -> (Vec<AnyElement>, Vec<(&'static str, AnyElement)>) {
        let needed = self.waiting_parts(t, rpc, cx);
        let knows = self.knows_its_devices(cx);
        let names = || needed.iter().map(|(what, _)| *what).collect::<Vec<_>>();
        if self.on_top.is_none() {
            self.on_top = Some(if knows { names() } else { Vec::new() });
        }
        if self.under_the_phones.is_none() && (knows || self.request_error.is_some()) {
            self.under_the_phones = Some(names());
        }
        let on_top = self.on_top.clone().unwrap_or_default();
        let (above, rest): (Vec<_>, Vec<_>) = needed
            .into_iter()
            .partition(|(what, _)| on_top.contains(what));
        (above.into_iter().map(|(_, part)| part).collect(), rest)
    }

    /// The phones and what follows them. `rest` is what needs the user and isn't on top;
    /// `computers`: whether nothing above lists the computers that can open this one.
    fn parts_below(
        &mut self,
        t: &RemoteTokens,
        rpc: bool,
        rest: Vec<(&'static str, AnyElement)>,
        computers: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut parts = Vec::new();
        parts.extend(self.phones_section(t, rpc, cx));
        // How long the lists are is known only then, and what stands under one would move.
        let Some(known) = self.under_the_phones.clone() else {
            return parts;
        };
        let (known, late): (Vec<_>, Vec<_>) =
            rest.into_iter().partition(|(what, _)| known.contains(what));
        parts.extend(known.into_iter().map(|(_, part)| part));
        if computers {
            parts.extend(self.computers_let_in_section(t, rpc, cx));
        }
        parts.extend(super::server_links::server_links_section(self, t, cx));
        parts.extend(self.screen_section(t, cx));
        // What comes while the page is open stands at its end.
        parts.extend(late.into_iter().map(|(_, part)| part));
        parts
    }

    /// Whether a read failed, so what this page lists may never come.
    pub(crate) fn could_not_ask(&self) -> bool {
        self.request_error.is_some()
    }

    /// Whether this computer said which phones and computers it is linked with.
    pub(crate) fn knows_its_devices(&self, cx: &gpui::App) -> bool {
        let links = self.server_links.get("").is_some_and(|links| links.loaded);
        !self.rpc_available(cx) || (self.paired_devices.is_some() && links)
    }

    /// Whether `part` is as high as it stays, so what follows it can be drawn: later it would be
    /// pushed. Once it was `known` it counts until the page closes.
    pub(super) fn stands(&mut self, part: &'static str, known: bool) -> bool {
        if known {
            self.stood.insert(part);
        }
        self.stood.contains(part)
    }

    /// The page opens with what it knew the last time, and reads it again.
    pub(super) fn start_with_the_last_answers(&mut self) {
        let paired: Option<Option<Vec<PairedDevice>>> = last_answer(PAGE, None, "paired");
        self.paired_devices = paired.flatten();
        self.still_open = last_answer(PAGE, None, "still open").unwrap_or_default();
        self.pair_again_waiting = last_answer(PAGE, None, "pair again").unwrap_or_default();
        self.access = last_answer(PAGE, None, "access");
        self.easy_before = last_answer(PAGE, None, "easy connect");
        let screen: Option<Option<RemoteScreenStatus>> = last_answer(PAGE, None, "screen");
        self.remote_screen.status = screen.flatten();
        self.remote_screen_mic.driver = last_answer(PAGE, None, "microphone");
        let links: Option<Option<Vec<LinkRow>>> = last_answer(PAGE, None, "links");
        if let Some(rows) = links.flatten() {
            let links = self.server_links.entry(String::new()).or_default();
            (links.rows, links.loaded) = (rows, true);
        }
    }

    /// Only what this computer said since the page opened, nothing secret, and nothing that waits
    /// for an answer: it may have had one by the next time, and would take its place away with it.
    /// The page then waits for what is true now.
    pub(super) fn keep_the_last_answers(&self) {
        let fresh = |answer| self.is_fresh(answer);
        if let Some(devices) = self
            .paired_devices
            .as_ref()
            .filter(|_| fresh(Answer::Paired))
        {
            let none_waits = self.pending_devices.is_empty();
            let devices = none_waits.then(|| devices.clone());
            keep_answer(PAGE, None, "paired", devices);
            keep_answer(PAGE, None, "still open", self.still_open.clone());
            keep_answer(PAGE, None, "pair again", self.pair_again_waiting);
        }
        if let Some(access) = self.access.as_ref().filter(|_| fresh(Answer::Access)) {
            keep_answer(PAGE, None, "access", access.clone());
        }
        if let Some(status) = &self.easy_connect {
            keep_answer(PAGE, None, "easy connect", status.without_secrets());
        }
        let screen = self.remote_screen.status.as_ref();
        if let Some(status) = screen.filter(|_| fresh(Answer::Screen)) {
            // Without its microphone the page would open with a row too few.
            let whole = self.remote_screen_mic.is_known();
            let status = remote_screen::status_to_keep(status).filter(|_| whole);
            keep_answer(PAGE, None, "screen", status);
        }
        let microphone = self.remote_screen_mic.driver.as_ref();
        if let Some(driver) = microphone.filter(|_| fresh(Answer::Microphone)) {
            let driver = RemoteScreenMicDriver {
                pipewire_fifo: None,
                ..driver.clone()
            };
            keep_answer(PAGE, None, "microphone", driver);
        }
        // One that failed counts as loaded, too.
        let links = self.server_links.get("");
        if let Some(links) = links.filter(|_| fresh(Answer::Links)) {
            keep_answer(PAGE, None, "links", rows_to_keep(&links.rows));
        }
    }

    /// Says over the window that a press didn't work.
    pub(super) fn say_it_failed(&self, error: &str, cx: &mut Context<Self>) {
        self.store
            .update(cx, |store, cx| store.toast("error", error, "", cx));
    }

    /// The pairings to do again, then every phone or computer that waits, with its code.
    fn waiting_parts(
        &mut self,
        t: &RemoteTokens,
        rpc: bool,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, AnyElement)> {
        let mut parts = Vec::new();
        if self.pair_again_waiting > 0 {
            let line = pair_again::pair_again_line(t, self.pair_again_waiting, cx);
            parts.push(("pair again", line));
        }
        // Without it, no phone or computer that is let in here can sign in.
        if self
            .paired_devices
            .as_ref()
            .is_some_and(|all| !all.is_empty())
        {
            let off = super::reach::ssh_off_line(self, t, rpc, cx).map(card_inset);
            let off = devices_section(t, "", None, None, off.into_iter().collect());
            parts.extend(off.map(|off| ("ssh", off)));
        }
        let waiting = paired_devices::waiting_rows(self, t, rpc, cx);
        let waiting = devices_section(t, "Waiting for you", None, None, waiting);
        parts.extend(waiting.map(|waiting| ("waiting", waiting)));
        parts
    }

    fn computers_let_in_section(
        &mut self,
        t: &RemoteTokens,
        rpc: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = paired_devices::computer_rows(self, t, rpc, cx);
        devices_section(t, "Can open this computer", None, None, rows)
    }

    fn phones_section(
        &mut self,
        t: &RemoteTokens,
        rpc: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let rows = if rpc {
            paired_devices::phone_rows(self, t, rpc, cx)
        } else {
            vec![inset(super::no_server_line(t))]
        };
        devices_section(t, "Your phones", None, None, rows)
    }

    /// Only the switch: what goes with it has a page of its own while it is on.
    fn screen_section(&mut self, t: &RemoteTokens, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = remote_screen::screen_switch(self, t, cx);
        devices_section(t, "This computer’s screen", None, None, vec![row])
    }

    /// The window of the computer you're on: whether agents may use it, its name and its icon.
    fn this_computer_dialog(
        &mut self,
        t: &RemoteTokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if !self.this_computer_open {
            return None;
        }
        let local = ghostex_gx_core::LOCAL_MACHINE_ID;
        let name = super::current_machine::computer_name(self);
        let p = t.p.nested_dialog();
        let mut body = v_flex().w_full().min_w_0().gap(px(14.0)).pr(px(2.0));
        if let Some(agents) = self.agents_row(t, local, cx) {
            body = body.child(list_group(t, "What it can do", vec![agents]));
        }
        let short = super::computer_icon::computer_short_name_field(self, t, local, window, cx);
        let icon = super::computer_icon::computer_icon_picker(self, t, local, window, cx);
        let letters = super::computer_letters::computer_letters_field(self, t, local, window, cx);
        body = body.child(list_group(
            t,
            "Name and icon",
            vec![
                list_row(
                    t,
                    "Name",
                    Some("Set by the system. Your phone and other computers show this name."),
                    value_text(t, name.clone()).into_any_element(),
                    None,
                ),
                list_row(
                    t,
                    "Short name",
                    Some("What this computer's Ghostex AI and Autopilot rows say, on every device. Leave it empty to use the name shown greyed."),
                    short,
                    None,
                ),
                list_row(
                    t,
                    "Icon",
                    Some("Marks this computer in the sidebar while more than one computer is there, on every device that reaches it."),
                    icon,
                    None,
                ),
                list_row(
                    t,
                    "Letters",
                    Some("Up to two characters on its icon, on every device, such as 14 and 16 for two Macs. Leave it empty for none."),
                    letters,
                    None,
                ),
            ],
        ));
        let viewport = window.viewport_size();
        let glyph = self.computer_glyph(local, cx);
        let sheet = settings_dialog_surface(&t.p, v_flex())
            .id("this-computer-dialog")
            .occlude()
            .w(px(512.0))
            .max_w(viewport.width - px(32.0))
            .max_h(viewport.height - px(32.0))
            .p(px(16.0))
            .gap(px(12.0))
            .font_family(MODAL_UI_FONT)
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(hsla(t.foreground))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(dialog_header(
                t,
                glyph,
                name,
                "This computer".to_owned(),
                false,
            ))
            .child(
                div()
                    .id("this-computer-dialog-body")
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(h_flex().w_full().justify_end().child(settings_button_sized(
                &p,
                "this-computer-close",
                "Done",
                None,
                ButtonVariant::Default,
                ButtonSize::Default,
                false,
                None,
                |tab: &mut RemoteTab, _window, cx| tab.close_this_computer(cx),
                cx,
            )))
            .into_any_element();
        Some(dialog_overlay(
            "this-computer-dialog-overlay",
            sheet,
            |tab: &mut RemoteTab, _window, cx| tab.close_this_computer(cx),
            window,
            cx,
        ))
    }

    fn close_this_computer(&mut self, cx: &mut Context<Self>) {
        self.this_computer_open = false;
        cx.notify();
    }

    /// "Agents can use it" of a computer in the user's group, which changes at once. `None` for one
    /// that isn't in it.
    pub(super) fn agents_row(
        &self,
        t: &RemoteTokens,
        id: &str,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let AgentsSwitch { on, locked, unsure } = *self.from_app.agents.get(id)?;
        if unsure {
            return Some(list_row(
                t,
                AGENTS_TITLE,
                Some(AGENTS_UNSURE),
                value_text(t, "Can’t be changed now").into_any_element(),
                None,
            ));
        }
        let set = self.from_app.set_agents.clone().filter(|_| !locked);
        let id = id.to_owned();
        Some(match set {
            Some(set) => list_switch_row(dialog_switch_row(
                t,
                "computer-agents",
                AGENTS_TITLE,
                AGENTS_INFO,
                on,
                move |_, cx| set(id.clone(), !on, cx),
                cx,
            )),
            None => list_row(
                t,
                AGENTS_TITLE,
                Some(AGENTS_INFO),
                value_text(
                    t,
                    if on {
                        "On · can’t be changed from here"
                    } else {
                        "Off · can’t be changed from here"
                    },
                )
                .into_any_element(),
                None,
            ),
        })
    }
}

pub(super) const AGENTS_TITLE: &str = "Agents can use it";
const AGENTS_UNSURE: &str = "Ghostex can’t tell for certain which of your computers this is. Connect to it once. If two of them say they are the same one, remove the one you don’t know in the list first.";
pub(super) const AGENTS_INFO: &str = "While it’s on for two computers, their agents can read, message and start chats on each other. It gives no direct access to files, terminal or screen. Phones that use all your computers can use a computer only while it’s on there.";
