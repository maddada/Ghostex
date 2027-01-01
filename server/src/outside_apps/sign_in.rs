//! The connect window and the sign-ins that wait for it.
//!
//! An app is let in only by the six characters its sign-in page shows, typed into the connect window
//! by the user. So a stranger who knows the address gets nowhere: their page shows other characters,
//! and nothing about them ever reaches the user's screen.
//!
//! Everything here is in memory and ends with gxserver.

use rand::RngExt as _;
use subtle::ConstantTimeEq;

use ghostex_gx_protocol::pairing::PAIRING_PIN_ALPHABET;

use super::oauth::{random_token, return_host, verifier_matches, SignIn};
use super::store::{token_hash, Level, Projects, There};

/// How long the connect window takes sign-ins.
pub(crate) const WINDOW_MS: i64 = 10 * 60 * 1000;
/// Wrong characters before the window closes.
pub(crate) const TRIES_MAX: u32 = 5;
/// Sign-ins that may wait. A new one past this pushes out the oldest, so strangers can't take every
/// place and keep it.
const WAITING_MAX: usize = 64;
/// New sign-ins taken in a minute: so few that nobody's page is pushed out in under two.
const BEGUN_A_MINUTE_MAX: usize = 30;
const CODE_CHARS: usize = 6;
/// The page may be behind Ghostex, where a browser slows its timers: the answer waits this long.
const ANSWER_MS: i64 = 10 * 60 * 1000;
/// The app has this long to fetch its tokens after the page went on to it.
const GRANT_MS: i64 = 60_000;
/// A spent grant is remembered this long: used again, somebody copied it.
const SPENT_MS: i64 = 10 * 60 * 1000;

/// What the user picked in the connect window. Nothing an app sends can change it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Picked {
    pub(crate) kind: Option<String>,
    pub(crate) level: Level,
    pub(crate) projects: Projects,
    pub(crate) computers: Vec<There>,
}

impl Default for Picked {
    /// Every window starts at the least.
    fn default() -> Self {
        Self {
            kind: None,
            level: Level::Look,
            projects: Projects::Only(Vec::new()),
            computers: Vec::new(),
        }
    }
}

impl Picked {
    fn is_nothing(&self) -> bool {
        let nothing = Projects::Only(Vec::new());
        self.projects == nothing && self.computers.iter().all(|there| there.projects == nothing)
    }
}

struct Window {
    id: String,
    ends_at_ms: i64,
    picked: Picked,
    wrong: u32,
    waiting: Vec<Waiting>,
    begun_at_ms: Vec<i64>,
}

struct Waiting {
    /// Known to the page that began this sign-in and to nobody else.
    page_hash: String,
    code: String,
    sign_in: SignIn,
}

struct Grant {
    code_hash: String,
    sign_in: SignIn,
    picked: Picked,
    ends_at_ms: i64,
    /// The app let in with it, once spent.
    app_id: Option<String>,
    /// It came a second time.
    copied: bool,
}

/// How a page's sign-in ended; its next look takes it.
struct Ended {
    page_hash: String,
    answer: Option<Answer>,
    until_ms: i64,
}

enum Answer {
    Yes(SignIn, Picked),
    No(SignIn),
}

#[derive(Default)]
pub(crate) struct SignIns {
    window: Option<Window>,
    ended: Vec<Ended>,
    grants: Vec<Grant>,
}

/// What the page gets: the characters it shows and the secret it asks with.
pub(crate) struct Begun {
    pub(crate) code: String,
    pub(crate) page_secret: String,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotBegun {
    /// No connect window is open.
    Closed,
    TooMany,
}

/// What the connect window shows once the characters were right, before Approve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Found {
    pub(crate) client_id: String,
    pub(crate) name: String,
    pub(crate) return_host: String,
    /// The address isn't the one the picked app is known to come back to.
    pub(crate) unusual_host: bool,
    pub(crate) picked: Picked,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Refused {
    /// No such window: it was closed, it ended, or another one opened.
    Closed,
    Wrong {
        left: u32,
    },
    NothingPicked,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PageAnswer {
    Waiting,
    Go(String),
    Over,
}

pub(crate) enum Redeemed {
    /// The caller stores the app, then asks [`SignIns::was_copied`].
    Good {
        sign_in: SignIn,
        picked: Picked,
    },
    /// Used before: whoever has it now may be a thief, so that app is signed out.
    Again {
        app_id: String,
    },
    Invalid,
}

impl SignIns {
    fn tidy(&mut self, now_ms: i64) {
        if self.window.as_ref().is_some_and(|w| w.ends_at_ms <= now_ms) {
            self.window = None;
        }
        self.ended.retain(|ended| ended.until_ms > now_ms);
        self.grants.retain(|grant| match grant.app_id {
            Some(_) => grant.ends_at_ms + SPENT_MS > now_ms,
            None => grant.ends_at_ms > now_ms,
        });
    }

    /// Opens the connect window; an earlier one closes, with its sign-ins and what was picked in it.
    pub(crate) fn open(&mut self, now_ms: i64) -> String {
        self.tidy(now_ms);
        let id = random_token();
        self.window = Some(Window {
            id: id.clone(),
            ends_at_ms: now_ms + WINDOW_MS,
            picked: Picked::default(),
            wrong: 0,
            waiting: Vec::new(),
            begun_at_ms: Vec::new(),
        });
        id
    }

    pub(crate) fn close(&mut self, window_id: &str) {
        if self.window.as_ref().is_some_and(|w| w.id == window_id) {
            self.window = None;
        }
    }

    pub(crate) fn is_open(&self, now_ms: i64) -> bool {
        self.window.as_ref().is_some_and(|w| w.ends_at_ms > now_ms)
    }

    fn window(&mut self, id: &str, now_ms: i64) -> Result<&mut Window, Refused> {
        self.tidy(now_ms);
        self.window
            .as_mut()
            .filter(|window| window.id == id)
            .ok_or(Refused::Closed)
    }

    /// Whether no window is open and no sign-in is under way.
    pub(crate) fn is_idle(&mut self, now_ms: i64) -> bool {
        self.tidy(now_ms);
        let answered = self.ended.iter().all(|ended| ended.answer.is_none());
        // A used code counts until its own minute is over, since its app may still be on its way
        // to the disk. After that it is only remembered, in case somebody has a copy.
        let through = |grant: &Grant| grant.app_id.is_some() && grant.ends_at_ms <= now_ms;
        self.window.is_none() && answered && self.grants.iter().all(through)
    }

    /// The user switched other apps off: a sign-in they said yes to, but that isn't through yet,
    /// ends too and can't finish when the door opens again. An app still on its way to the disk with
    /// a used code is let go there (`door.rs` `let_in`), so that code holds no door open either.
    pub(crate) fn end_all(&mut self, now_ms: i64) {
        self.window = None;
        for ended in &mut self.ended {
            ended.answer = None;
        }
        self.grants.retain(|grant| grant.app_id.is_some());
        for used in &mut self.grants {
            used.ends_at_ms = used.ends_at_ms.min(now_ms);
        }
    }

    pub(crate) fn pick(&mut self, id: &str, picked: Picked, now_ms: i64) -> Result<(), Refused> {
        self.window(id, now_ms)?.picked = picked;
        Ok(())
    }

    /// An app sent the user's browser here.
    pub(crate) fn begin(&mut self, sign_in: SignIn, now_ms: i64) -> Result<Begun, NotBegun> {
        self.tidy(now_ms);
        let window = self.window.as_mut().ok_or(NotBegun::Closed)?;
        window.begun_at_ms.retain(|at| at + 60_000 > now_ms);
        if window.begun_at_ms.len() >= BEGUN_A_MINUTE_MAX {
            return Err(NotBegun::TooMany);
        }
        window.begun_at_ms.push(now_ms);
        let code = loop {
            let code = new_code();
            if !window.waiting.iter().any(|waiting| waiting.code == code) {
                break code;
            }
        };
        let page_secret = random_token();
        if window.waiting.len() >= WAITING_MAX {
            window.waiting.remove(0);
        }
        window.waiting.push(Waiting {
            page_hash: token_hash(&page_secret),
            code: code.clone(),
            sign_in,
        });
        Ok(Begun { code, page_secret })
    }

    /// Finds the sign-in the typed characters belong to. Five wrong tries close the window.
    fn find(&mut self, id: &str, typed: &str, now_ms: i64) -> Result<usize, Refused> {
        let window = self.window(id, now_ms)?;
        let typed = tidy_code(typed);
        let found = window
            .waiting
            .iter()
            .position(|waiting| waiting.code.as_bytes().ct_eq(typed.as_bytes()).into());
        if let Some(at) = found {
            return Ok(at);
        }
        window.wrong += 1;
        let left = TRIES_MAX.saturating_sub(window.wrong);
        if left == 0 {
            self.window = None;
        }
        Err(Refused::Wrong { left })
    }

    /// Who the characters belong to, for the user to read before Approve.
    pub(crate) fn look(&mut self, id: &str, typed: &str, now_ms: i64) -> Result<Found, Refused> {
        let at = self.find(id, typed, now_ms)?;
        let window = self.window(id, now_ms)?;
        let sign_in = &window.waiting[at].sign_in;
        let host = return_host(&sign_in.redirect);
        Ok(Found {
            client_id: sign_in.client.id.clone(),
            name: sign_in.client.name.clone(),
            unusual_host: super::apps::is_unusual_host(window.picked.kind.as_deref(), &host),
            return_host: host,
            picked: window.picked.clone(),
        })
    }

    /// The user's yes or no, with the characters again: a caller without them decides nothing. What
    /// is granted is what the window holds at this moment, and the window closes with a yes.
    pub(crate) fn decide(
        &mut self,
        id: &str,
        typed: &str,
        yes: bool,
        now_ms: i64,
    ) -> Result<(), Refused> {
        let at = self.find(id, typed, now_ms)?;
        let window = self.window(id, now_ms)?;
        if yes && window.picked.is_nothing() {
            return Err(Refused::NothingPicked);
        }
        let picked = window.picked.clone();
        let waiting = window.waiting.remove(at);
        let answer = if yes {
            self.window = None;
            Answer::Yes(waiting.sign_in, picked)
        } else {
            Answer::No(waiting.sign_in)
        };
        self.ended.push(Ended {
            page_hash: waiting.page_hash,
            answer: Some(answer),
            until_ms: now_ms + ANSWER_MS,
        });
        Ok(())
    }

    /// The page asks how its sign-in stands. The address to go to is given once, and the app's code
    /// is made only then, so its minute starts when the browser goes on.
    pub(crate) fn page(&mut self, page_secret: &str, now_ms: i64) -> PageAnswer {
        self.tidy(now_ms);
        let hash = token_hash(page_secret);
        let is = |kept: &str| bool::from(kept.as_bytes().ct_eq(hash.as_bytes()));
        if let Some(ended) = self.ended.iter_mut().find(|ended| is(&ended.page_hash)) {
            return match ended.answer.take() {
                None => PageAnswer::Over,
                Some(Answer::No(sign_in)) => PageAnswer::Go(sign_in.denied_location()),
                Some(Answer::Yes(sign_in, picked)) => {
                    let code = random_token();
                    let location = sign_in.code_location(&code);
                    self.grants.push(Grant {
                        code_hash: token_hash(&code),
                        sign_in,
                        picked,
                        ends_at_ms: now_ms + GRANT_MS,
                        app_id: None,
                        copied: false,
                    });
                    PageAnswer::Go(location)
                }
            };
        }
        let waits = self
            .window
            .as_ref()
            .is_some_and(|window| window.waiting.iter().any(|w| is(&w.page_hash)));
        if waits {
            PageAnswer::Waiting
        } else {
            PageAnswer::Over
        }
    }

    /// Whether a page with this secret is waiting or has its answer lying here.
    pub(crate) fn knows_page(&self, page_secret: &str) -> bool {
        let hash = token_hash(page_secret);
        let is = |kept: &str| bool::from(kept.as_bytes().ct_eq(hash.as_bytes()));
        let waits = |window: &Window| window.waiting.iter().any(|w| is(&w.page_hash));
        self.window.as_ref().is_some_and(waits) || self.ended.iter().any(|e| is(&e.page_hash))
    }

    /// The app trades its code for tokens. A code is spent by its first try, right or wrong. The
    /// redirect address may be missing (OAuth 2.1 dropped it here); sent, it has to be the same.
    /// `app_id` is the id the app gets, noted at once: a second use meanwhile names it.
    pub(crate) fn redeem(
        &mut self,
        code: &str,
        client_id: &str,
        redirect: Option<&str>,
        verifier: &str,
        app_id: &str,
        now_ms: i64,
    ) -> Redeemed {
        self.tidy(now_ms);
        let hash = token_hash(code);
        let Some(at) = self
            .grants
            .iter()
            .position(|grant| grant.code_hash.as_bytes().ct_eq(hash.as_bytes()).into())
        else {
            return Redeemed::Invalid;
        };
        let grant = &mut self.grants[at];
        if let Some(app_id) = grant.app_id.clone() {
            // Told once; whoever repeats it doesn't ring the user's bell again.
            return if std::mem::replace(&mut grant.copied, true) {
                Redeemed::Invalid
            } else {
                Redeemed::Again { app_id }
            };
        }
        let good = grant.sign_in.client.id == client_id
            && redirect.is_none_or(|redirect| redirect == grant.sign_in.redirect)
            && verifier_matches(verifier, &grant.sign_in.challenge);
        if !good {
            self.grants.remove(at);
            return Redeemed::Invalid;
        }
        grant.app_id = Some(app_id.to_string());
        let (sign_in, picked) = (grant.sign_in.clone(), grant.picked.clone());
        Redeemed::Good { sign_in, picked }
    }

    fn grant(&mut self, code: &str) -> Option<&mut Grant> {
        let hash = token_hash(code);
        self.grants.iter_mut().find(|grant| grant.code_hash == hash)
    }

    /// Whether the code came a second time while its app was being stored. The second one signs
    /// the app out itself, but may have looked before the app was there.
    pub(crate) fn was_copied(&mut self, code: &str) -> bool {
        self.grant(code).is_some_and(|grant| grant.copied)
    }

    /// The app couldn't be stored: its code works again until it ends.
    pub(crate) fn give_back(&mut self, code: &str) {
        if let Some(grant) = self.grant(code).filter(|grant| !grant.copied) {
            grant.app_id = None;
        }
    }
}

fn new_code() -> String {
    let mut rng = rand::rng();
    (0..CODE_CHARS)
        .map(|_| PAIRING_PIN_ALPHABET[rng.random_range(0..PAIRING_PIN_ALPHABET.len())] as char)
        .collect()
}

/// Lower case, spaces and dashes are how people type; nothing else is guessed.
fn tidy_code(typed: &str) -> String {
    typed
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .take(CODE_CHARS + 1)
        .collect::<String>()
        .to_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::super::oauth::Client;
    use super::*;

    const VERIFIER: &str = "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk";
    const BACK: &str = "https://claude.ai/api/mcp/auth_callback";

    fn from(name: &str) -> SignIn {
        SignIn {
            client: Client {
                id: format!("client of {name}"),
                name: name.into(),
                redirects: vec![BACK.into()],
            },
            redirect: BACK.into(),
            challenge: "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM".into(),
            state: Some("s".into()),
            origin: "https://a.example".into(),
        }
    }

    fn picked(level: Level) -> Picked {
        Picked {
            kind: Some("claude".into()),
            level,
            projects: Projects::All,
            computers: Vec::new(),
        }
    }

    fn wrong_code(right: &str) -> String {
        let first = if right.starts_with('A') { 'B' } else { 'A' };
        format!("{first}{}", &right[1..])
    }

    fn code_in(answer: PageAnswer) -> String {
        let PageAnswer::Go(location) = answer else {
            panic!("the page doesn't go on");
        };
        let url = url::Url::parse(&location).unwrap();
        let code = url.query_pairs().find(|(name, _)| name == "code");
        code.unwrap().1.into_owned()
    }

    #[test]
    fn nobody_waits_without_an_open_window() {
        let mut all = SignIns::default();
        assert_eq!(all.begin(from("Claude"), 0).err(), Some(NotBegun::Closed));
        let id = all.open(0);
        assert!(all.begin(from("Claude"), WINDOW_MS - 1).is_ok());
        assert!(all.begin(from("Claude"), WINDOW_MS).is_err());
        assert_eq!(all.look(&id, "AAAAAA", WINDOW_MS), Err(Refused::Closed));
    }

    #[test]
    fn a_stranger_in_the_same_window_gets_nothing() {
        let mut all = SignIns::default();
        let id = all.open(0);
        all.pick(&id, picked(Level::Send), 0).unwrap();
        let stranger = all.begin(from("Claude"), 1).unwrap();
        let mine = all.begin(from("Claude"), 2).unwrap();
        assert_ne!(stranger.code, mine.code);
        all.decide(&id, &mine.code.to_lowercase(), true, 3).unwrap();
        assert_eq!(all.page(&stranger.page_secret, 4), PageAnswer::Over);
        let code = code_in(all.page(&mine.page_secret, 4));
        // The address to go to is given once.
        assert_eq!(all.page(&mine.page_secret, 5), PageAnswer::Over);
        let good = all.redeem(&code, "client of Claude", None, VERIFIER, "a", 5);
        assert!(matches!(good, Redeemed::Good { picked, .. } if picked.level == Level::Send));
        // The characters worked once, and their window is gone.
        assert_eq!(all.look(&id, &mine.code, 6), Err(Refused::Closed));
    }

    #[test]
    fn five_wrong_tries_close_the_window() {
        let mut all = SignIns::default();
        let id = all.open(0);
        all.pick(&id, picked(Level::Look), 0).unwrap();
        let code = all.begin(from("Claude"), 0).unwrap().code;
        for left in (1..TRIES_MAX).rev() {
            let answer = all.decide(&id, &wrong_code(&code), true, 1);
            assert_eq!(answer, Err(Refused::Wrong { left }));
        }
        assert!(all.look(&id, &code, 1).is_ok());
        let last = all.look(&id, &wrong_code(&code), 1);
        assert_eq!(last, Err(Refused::Wrong { left: 0 }));
        assert_eq!(all.look(&id, &code, 1), Err(Refused::Closed));
    }

    #[test]
    fn what_was_picked_belongs_to_one_window() {
        let mut all = SignIns::default();
        let first = all.open(0);
        all.pick(&first, picked(Level::Start), 0).unwrap();
        let old = all.begin(from("Claude"), 0).unwrap();
        let second = all.open(1);
        assert_eq!(
            all.look(&second, &old.code, 1),
            Err(Refused::Wrong { left: 4 })
        );
        let again = all.pick(&first, picked(Level::Start), 1);
        assert_eq!(again, Err(Refused::Closed));
        let new = all.begin(from("Claude"), 1).unwrap();
        assert_eq!(
            all.look(&second, &new.code, 1).unwrap().picked,
            Picked::default()
        );
        let nothing = all.decide(&second, &new.code, true, 1);
        assert_eq!(nothing, Err(Refused::NothingPicked));
        // A later choice counts, also after the sign-in began.
        all.pick(&second, picked(Level::Send), 2).unwrap();
        assert_eq!(
            all.look(&second, &new.code, 2).unwrap().picked.level,
            Level::Send
        );
    }

    #[test]
    fn a_code_fits_only_its_app_and_only_once() {
        let granted = |all: &mut SignIns| {
            let id = all.open(0);
            all.pick(&id, picked(Level::Look), 0).unwrap();
            let begun = all.begin(from("Claude"), 0).unwrap();
            all.decide(&id, &begun.code, true, 0).unwrap();
            code_in(all.page(&begun.page_secret, 0))
        };
        let mut all = SignIns::default();
        for (client, back, verifier, at) in [
            ("client of Grok", BACK, VERIFIER, 1),
            ("client of Claude", "https://evil.example/", VERIFIER, 1),
            ("client of Claude", BACK, "x", 1),
            ("client of Claude", BACK, VERIFIER, GRANT_MS),
        ] {
            let code = granted(&mut all);
            let answer = all.redeem(&code, client, Some(back), verifier, "a", at);
            assert!(matches!(answer, Redeemed::Invalid));
            let after = all.redeem(&code, "client of Claude", Some(BACK), VERIFIER, "app-1", 1);
            assert!(
                matches!(after, Redeemed::Invalid),
                "a wrong try spends the code"
            );
        }
        let code = granted(&mut all);
        let good = all.redeem(&code, "client of Claude", Some(BACK), VERIFIER, "app-1", 1);
        assert!(matches!(good, Redeemed::Good { .. }));
        assert!(!all.was_copied(&code));
        let mut again = |id| {
            let late = GRANT_MS + 1;
            all.redeem(&code, "client of Claude", Some(BACK), VERIFIER, id, late)
        };
        assert!(matches!(again("b"), Redeemed::Again { app_id } if app_id == "app-1"));
        assert!(matches!(again("c"), Redeemed::Invalid), "told once");
        assert!(all.was_copied(&code));

        // An app that couldn't be stored may bring its code again.
        let code = granted(&mut all);
        for id in ["x", "y"] {
            let good = all.redeem(&code, "client of Claude", Some(BACK), VERIFIER, id, 1);
            assert!(matches!(good, Redeemed::Good { .. }));
            all.give_back(&code);
        }
    }

    #[test]
    fn a_no_sends_the_app_back_without_a_code() {
        let mut all = SignIns::default();
        let id = all.open(0);
        let begun = all.begin(from("Claude"), 0).unwrap();
        all.decide(&id, &begun.code, false, 0).unwrap();
        let PageAnswer::Go(location) = all.page(&begun.page_secret, 0) else {
            panic!("no answer");
        };
        assert!(location.contains("error=access_denied") && !location.contains("code="));
        assert!(all.is_open(1), "the user can go on with another sign-in");
    }

    #[test]
    fn off_ends_a_sign_in_that_was_allowed_but_isnt_through() {
        let mut all = SignIns::default();
        let allowed = |all: &mut SignIns| {
            let window = all.open(0);
            all.pick(&window, picked(Level::Look), 0).unwrap();
            let begun = all.begin(from("Claude"), 0).unwrap();
            all.decide(&window, &begun.code, true, 0).unwrap();
            begun.page_secret
        };
        let page = allowed(&mut all);
        assert!(!all.is_idle(1));
        all.end_all(1);
        assert!(all.is_idle(1));
        assert_eq!(all.page(&page, 1), PageAnswer::Over);

        // Also when the app has its code already.
        let page = allowed(&mut all);
        let code = code_in(all.page(&page, 1));
        assert!(!all.is_idle(1));
        assert!(all.grant(&code).is_some());
        all.end_all(1);
        assert!(all.is_idle(1) && all.grant(&code).is_none());

        // A used code stays known, but holds the door for nobody any more: `let_in` lets an app that
        // was just being stored go again.
        let page = allowed(&mut all);
        let code = code_in(all.page(&page, 1));
        let used = all.redeem(&code, "client of Claude", None, VERIFIER, "a", 2);
        assert!(matches!(used, Redeemed::Good { .. }));
        assert!(!all.is_idle(3));
        all.end_all(3);
        assert!(all.is_idle(3) && all.grant(&code).is_some());
    }

    #[test]
    fn a_page_behind_ghostex_still_gets_its_answer() {
        let mut all = SignIns::default();
        let id = all.open(0);
        all.pick(&id, picked(Level::Look), 0).unwrap();
        let begun = all.begin(from("Claude"), 0).unwrap();
        all.decide(&id, &begun.code, true, 0).unwrap();
        let late = ANSWER_MS - 1;
        let code = code_in(all.page(&begun.page_secret, late));
        let good = all.redeem(
            &code,
            "client of Claude",
            None,
            VERIFIER,
            "a",
            late + GRANT_MS - 1,
        );
        assert!(matches!(good, Redeemed::Good { .. }));
    }

    #[test]
    fn strangers_cannot_keep_the_places() {
        let mut all = SignIns::default();
        let id = all.open(0);
        let mine = all.begin(from("Claude"), 0).unwrap();
        let mut taken = 0;
        for at in (0..120_000).step_by(500) {
            taken += usize::from(all.begin(from("Stranger"), at).is_ok());
        }
        assert!(taken < WAITING_MAX);
        assert_eq!(all.look(&id, &mine.code, 120_000).unwrap().name, "Claude");
        assert_eq!(
            all.begin(from("Claude"), 119_900).err(),
            Some(NotBegun::TooMany)
        );
    }
}
