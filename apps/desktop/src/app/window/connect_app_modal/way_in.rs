//! The step "How should it reach this computer?": Ghostex's tunnel, Tailscale Funnel or an address
//! of the user's own, and what Tailscale Funnel still needs, one step after the other.
//!
//! CDXC:OutsideApps 2027-01-01 WHY: Ghostex reads what Tailscale has set and opens the right page, and never changes anything there: every step is the user's own click or command, because Funnel opens a public address. The tunnel stands first because it needs none of this.
//! SEE-ALSO: server/src/outside_apps/funnel.rs (what is read).

use super::*;

const DNS_PAGE: &str = "https://console.tailscale.com/admin/dns";
const ACCESS_PAGE: &str = "https://console.tailscale.com/admin/acls";
const DOWNLOAD_PAGE: &str = "https://tailscale.com/download";
/// What allows Funnel, as Tailscale's own help shows it.
const POLICY: &str = "\"nodeAttrs\": [\n  {\n    \"target\": [\"autogroup:member\"],\n    \"attr\": [\"funnel\"],\n  },\n],";

/// Funnel's steps in their order: gxserver's name for it, what to do, and what it is once done.
const STEPS: [(&str, &str, &str); 6] = [
    ("installed", "Install Tailscale", "Tailscale"),
    ("signedIn", "Turn Tailscale on and sign in", "signed in"),
    ("magicDns", "Turn on MagicDNS", "MagicDNS"),
    ("https", "Turn on HTTPS certificates", "HTTPS certificates"),
    ("allowed", "Allow Funnel", "Funnel is allowed"),
    (
        "passes",
        "Lead Funnel to Ghostex",
        "Funnel leads to Ghostex",
    ),
];

/// Whether the address in use is one of Tailscale's.
pub(super) fn is_tailscale(state: &Value) -> bool {
    let own = state["ownAddress"].as_str().unwrap_or_default();
    let host = own.trim_start_matches("https://").split(':').next();
    state["way"] == "own" && host.is_some_and(|host| host.ends_with(".ts.net"))
}

impl GpuiConnectAppWindow {
    fn open_way(&mut self, way: Value, window: &mut Window, cx: &mut Context<Self>) {
        self.asked_way = way.clone();
        self.open(way, window, cx);
    }

    pub(super) fn choose_tunnel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_way(json!({ "way": "tunnel" }), window, cx);
    }

    pub(super) fn choose_own(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.own_open = true;
        let had = self.state["ownAddress"].as_str().unwrap_or_default();
        let had = had.to_string();
        self.own_address.update(cx, |input, cx| {
            if input.value().is_empty() {
                input.set_value(had, window, cx);
            }
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn use_own_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let address = self.own_address.read(cx).value().trim().to_string();
        if !address.is_empty() {
            self.open_way(json!({ "way": "own", "address": address }), window, cx);
        }
    }

    pub(super) fn choose_funnel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.funnel = Value::Null;
        self.funnel_missing.clear();
        self.at(Stage::Funnel);
        self.check_funnel(window, cx);
    }

    fn check_funnel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let ask = json!({ "op": "funnel" });
        self.call(ask, window, cx, |this, answer, _, _| {
            // The user went back meanwhile, perhaps on to another way.
            if this.stage != Stage::Funnel {
                return;
            }
            this.busy = false;
            match answer {
                Ok(funnel) => {
                    if this.funnel.is_null() {
                        let missing = STEPS.iter().filter(|(key, ..)| funnel[*key] != true);
                        this.funnel_missing = missing.map(|(key, ..)| *key).collect();
                    }
                    this.funnel = funnel;
                }
                Err(refusal) => this.refused(refusal),
            }
        });
    }

    fn funnel_is_ready(&self) -> bool {
        STEPS.iter().all(|(key, ..)| self.funnel[*key] == true)
            && self.funnel["address"].is_string()
    }

    fn use_funnel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.funnel_is_ready() {
            let address = self.funnel["address"].clone();
            self.open_way(json!({ "way": "own", "address": address }), window, cx);
        }
    }

    /// Back to the ways in, from an address that didn't open or that the user wants to change.
    pub(super) fn other_way_link(&self, cx: &mut Context<Self>) -> AnyElement {
        self.link(
            "connect-app-other-way",
            "Choose another way in",
            |this, _, cx| this.back_to(Stage::Way, cx),
            cx,
        )
    }

    fn back_to(&mut self, stage: Stage, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.end_window(cx);
        self.error = None;
        self.offer = None;
        self.own_open = false;
        self.at(stage);
        cx.notify();
    }

    pub(super) fn back_button(&self, stage: Stage, cx: &mut Context<Self>) -> AnyElement {
        modal_action_button(
            &self.palette,
            "connect-app-back",
            "Back",
            None,
            ModalButtonTone::Neutral,
            false,
            move |this: &mut Self, _, cx| {
                // A check still on its way answers into a page that is gone.
                if this.stage == Stage::Funnel {
                    this.busy = false;
                }
                this.back_to(stage, cx)
            },
            cx,
        )
    }

    pub(super) fn funnel_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let ready = self.funnel_is_ready();
        modal_action_button(
            &p,
            "connect-app-funnel-next",
            if ready {
                "Use this address"
            } else {
                "Check again"
            },
            self.busy.then(|| modal_spinner(p.primary_button_text())),
            ModalButtonTone::Primary,
            self.busy,
            |this: &mut Self, window, cx| this.funnel_next(window, cx),
            cx,
        )
    }

    /// Looks at Tailscale again, or takes its address once every step is done.
    pub(super) fn funnel_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.funnel_is_ready() {
            self.use_funnel(window, cx);
        } else {
            self.check_funnel(window, cx);
        }
    }

    // ---- drawing ---------------------------------------------------------------------------------

    /// One way in: its name, what it needs, and a word on the one to take.
    fn way_card(
        &self,
        id: &'static str,
        name: &'static str,
        badge: Option<&'static str>,
        needs: &'static str,
        choose: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = self.palette;
        let badge = badge.map(|badge| {
            div()
                .flex_shrink_0()
                .px(px(7.0))
                .rounded_full()
                .bg(hsla(p.raised_hover))
                .text_size(px(11.0))
                .line_height(px(18.0))
                .child(tr_text(badge))
        });
        v_flex()
            .id(id)
            .role(gpui::Role::Button)
            .aria_label(tr_text(name))
            .w_full()
            .gap(px(3.0))
            .px(px(14.0))
            .py(px(11.0))
            .rounded(px(MODAL_RADIUS_SECTION))
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.panel))
            .cursor_pointer()
            .hover(move |card| card.bg(hsla(p.raised_hover)))
            .on_press(cx, choose)
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .items_center()
                    .child(self.line(name).font_weight(FontWeight::MEDIUM))
                    .children(badge),
            )
            .child(modal_hint(&p, needs))
    }

    pub(super) fn way_body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let connected = self.state["apps"].as_array();
        let connected = connected.is_some_and(|apps| !apps.is_empty());
        let in_use = match () {
            _ if !connected => "",
            _ if is_tailscale(&self.state) => "funnel",
            _ if self.state["way"] == "own" => "own",
            _ => "tunnel",
        };
        let badge = |way: &str| (in_use == way).then_some("In use now");
        let tunnel = self.way_card(
            "connect-app-way-tunnel",
            "Ghostex's tunnel",
            badge("tunnel").or((!connected).then_some("Recommended")),
            "Nothing to set up. The address comes from OpenTunnel, a service Ghostex doesn't run.",
            |this, window, cx| this.choose_tunnel(window, cx),
            cx,
        );
        let funnel = self.way_card(
            "connect-app-way-funnel",
            "Tailscale Funnel",
            badge("funnel"),
            "An address from your own Tailscale account, with a few steps to do once. This computer's Tailscale name goes into a public list.",
            |this, window, cx| this.choose_funnel(window, cx),
            cx,
        );
        let own = if self.own_open {
            modal_panel(&p)
                .px(px(14.0))
                .py(px(11.0))
                .gap(px(8.0))
                .child(self.line("My own address").font_weight(FontWeight::MEDIUM))
                .child(self.own_address_part(window, cx))
                .into_any_element()
        } else {
            self.way_card(
                "connect-app-way-own",
                "My own address",
                badge("own"),
                "For a domain of yours that already leads to this computer.",
                |this, window, cx| this.choose_own(window, cx),
                cx,
            )
            .into_any_element()
        };
        let which = if connected {
            "The apps you connected before know the address in use now. With another one, you connect them again."
        } else {
            "Not sure? Take the tunnel. Only apps you approve get in, whichever you pick."
        };
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(modal_hint(&p, which))
            .child(tunnel)
            .child(funnel)
            .child(own)
            .into_any_element()
    }

    fn own_address_part(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        let port = self.state["ownPort"].to_string();
        v_flex()
            .w_full()
            .gap(px(8.0))
            .child(
                h_flex()
                    .w_full()
                    .gap(px(8.0))
                    .child(div().flex_1().min_w_0().child(modal_text_input(
                        &p,
                        &self.own_address,
                        self.busy,
                        window,
                        cx,
                    )))
                    .child(div().flex_shrink_0().child(modal_action_button(
                        &p,
                        "connect-app-own-use",
                        "Use it",
                        None,
                        ModalButtonTone::Primary,
                        self.busy || self.own_address.read(cx).value().trim().is_empty(),
                        |this: &mut Self, window, cx| this.use_own_address(window, cx),
                        cx,
                    ))),
            )
            .child(modal_hint(
                &p,
                tr_args(
                    "Your proxy has to send this address to 127.0.0.1:{port} on this computer and keep the Host header.",
                    &[("port", &port)],
                ),
            ))
            .into_any_element()
    }

    pub(super) fn funnel_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = self.palette;
        if self.funnel.is_null() {
            return if self.busy {
                self.spinner_row("Looking at Tailscale on this computer…")
            } else {
                div().into_any_element()
            };
        }
        let done = |key: &str| self.funnel[key] == true;
        type Steps = Vec<&'static (&'static str, &'static str, &'static str)>;
        let (steps, before): (Steps, Steps) = STEPS
            .iter()
            .partition(|(key, ..)| self.funnel_missing.contains(key) || !done(key));
        let mut body = v_flex().w_full().gap(px(12.0));
        if !before.is_empty() {
            let names: Vec<_> = before.iter().map(|step| tr_text(step.2)).collect();
            let names = tr_args("Already set: {names}.", &[("names", &names.join(", "))]);
            body = body.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(10.0))
                    .child(self.mark(true, 0))
                    .child(modal_hint(&p, names).flex_1().min_w_0().pt(px(0.5))),
            );
        }
        let next = steps.iter().position(|(key, ..)| !done(key));
        for (index, (key, title, _)) in steps.iter().enumerate() {
            let is_next = next == Some(index);
            let part = v_flex()
                .flex_1()
                .min_w_0()
                .gap(px(8.0))
                .child(
                    self.line(*title)
                        .when(is_next, |title| title.font_weight(FontWeight::MEDIUM))
                        .when(!is_next, |title| title.text_color(hsla(p.muted))),
                )
                .when(is_next, |part| part.children(self.step_parts(key, cx)));
            body = body.child(
                h_flex()
                    .w_full()
                    .items_start()
                    .gap(px(10.0))
                    .child(self.mark(done(key), index + 1))
                    .child(part),
            );
        }
        if self.funnel_is_ready() {
            let address = text(&self.funnel["address"]);
            body = body.child(self.line("Everything is set. This is the address:"));
            body = body.child(self.copy_row("connect-app-funnel-address", address, cx));
        }
        body.into_any_element()
    }

    /// A step's number, or a tick once it is done.
    fn mark(&self, done: bool, number: usize) -> AnyElement {
        let p = self.palette;
        let mark = div()
            .mt(px(0.5))
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_center()
            .size(px(18.0))
            .rounded_full()
            .border_1()
            .border_color(hsla(p.hairline))
            .bg(hsla(p.raised))
            .text_size(px(11.0))
            .line_height(px(15.0))
            .font_weight(FontWeight::MEDIUM);
        if done {
            mark.child(modal_icon(CHECK_ICON, 11.0, p.success))
        } else {
            mark.child(SharedString::from(number.to_string()))
        }
        .into_any_element()
    }

    fn page_button(
        &self,
        label: &'static str,
        page: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let open = modal_action_button(
            &self.palette,
            "connect-app-funnel-page",
            label,
            None,
            ModalButtonTone::Neutral,
            false,
            move |this: &mut Self, _, cx| {
                (this.host)(ConnectAppCommand::OpenUrl(page.to_string()), cx)
            },
            cx,
        );
        h_flex()
            .child(div().w(px(230.0)).child(open))
            .into_any_element()
    }

    /// What to do for the step that is next.
    fn step_parts(&self, key: &str, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let p = self.palette;
        let say = |words: &'static str| modal_hint(&p, words).into_any_element();
        match key {
            "installed" => vec![
                say("It gives this computer the address the app comes to."),
                self.page_button("Get Tailscale", DOWNLOAD_PAGE, cx),
            ],
            "signedIn" => {
                let mut parts = vec![say(
                    "Open Tailscale on this computer and sign in, until it says it is connected.",
                )];
                if let Some(command) = self.funnel["signInCommand"].as_str() {
                    parts[0] =
                        say("Run this in a terminal on this computer and open the link it prints.");
                    parts.push(self.copy_row("connect-app-funnel-up", command.to_string(), cx));
                }
                parts
            }
            "magicDns" => vec![
                say("On Tailscale's DNS page, press Enable MagicDNS."),
                self.page_button("Open the DNS page", DNS_PAGE, cx),
            ],
            "https" => {
                let host = text(&self.funnel["host"]);
                let public = tr_args(
                    "This makes a name public: {host} goes into a list of web certificates that anyone can read. If it says too much, rename the computer in Tailscale first.",
                    &[("host", &host)],
                );
                vec![
                    say(
                        "On Tailscale's DNS page, go down to HTTPS Certificates and press Enable HTTPS.",
                    ),
                    modal_hint(&p, public)
                        .text_color(hsla(p.foreground))
                        .into_any_element(),
                    self.page_button("Open the DNS page", DNS_PAGE, cx),
                ]
            }
            "allowed" => vec![
                say(
                    "On Tailscale's Access controls page, find Funnel and press Add Funnel to policy.",
                ),
                self.page_button("Open Access controls", ACCESS_PAGE, cx),
                say("No such button? Paste this into the policy there and save it:"),
                self.copy_row("connect-app-funnel-policy", POLICY.to_string(), cx),
                modal_hint(
                    &p,
                    "This lets every member of your Tailscale network switch Funnel on for their own computers, not only you.",
                )
                .text_color(hsla(p.foreground))
                .into_any_element(),
            ],
            _ => match self.funnel["command"].as_str() {
                Some(command) => vec![
                    say(
                        "Run this in a terminal on this computer. If it prints a link, open the link and approve.",
                    ),
                    self.copy_row("connect-app-funnel-command", command.to_string(), cx),
                    say("It stays on after a restart, until you switch it off."),
                ],
                None if self.funnel["portsTaken"] == true => vec![say(
                    "Funnel's three ports on this computer all lead to something else already. Free one in Tailscale, or go back and take the tunnel.",
                )],
                None => vec![say(
                    "Tailscale didn't say what it leads where. Check again in a moment.",
                )],
            },
        }
    }
}
