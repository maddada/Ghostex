//! Gives a terminal its sign-in on the click: the spare when it answers, a new one when not.

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        mpsc::{self, Receiver, Sender},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

use super::{
    keeper::Keeper,
    master::Master,
    sign_ins::{Login, SignIns},
};

/// The spare gets twice as long as its last answer took, within these, before a new sign-in is
/// started beside it.
const PATIENCE: (Duration, Duration) = (Duration::from_millis(150), Duration::from_secs(1));
/// How long the terminal's command waits to hear whether there will be one: the ssh config, the
/// files it names and the agent are looked at for that, beside the request for the command itself.
const DECIDED_WITHIN: Duration = Duration::from_millis(300);
/// How long a sign-in waits for the terminal's shell. After that it ends unused.
const TAKEN_WITHIN: Duration = Duration::from_secs(30);
/// How long the terminal's ssh may take from its start until it is through the socket, which is on
/// this computer. One that comes later signs in by itself.
const THROUGH_WITHIN: Duration = Duration::from_secs(3);

/// A sign-in on its way to the terminal that is being opened. Dropped without
/// [`Self::leave_to_the_terminal`], it ends.
pub struct HandOver {
    pub(super) socket: PathBuf,
    decided: Receiver<bool>,
    left: Sender<()>,
}

impl HandOver {
    /// On the click, beside everything else that has to be done for the terminal. `login` is how
    /// that terminal's own ssh would sign in.
    pub fn start(keeper: Arc<Keeper>, login: Login) -> Option<Self> {
        let socket = keeper.computer.new_socket()?;
        // The terminal's shell waits while this file is there, so it has to be there first.
        fs::File::create(under_way(&socket)).ok()?;
        let (decide, decided) = mpsc::channel();
        let (left, was_left) = mpsc::channel();
        let path = socket.clone();
        let started = thread::Builder::new()
            .name("ghostex-terminal-sign-in".into())
            .spawn(move || {
                let master = sign_in(&keeper, login, &decide)
                    .and_then(|mut master| master.move_to(&path).then_some(master));
                let _ = fs::remove_file(under_way(&path));
                let Some(master) = master.filter(|_| was_left.recv().is_ok()) else {
                    return;
                };
                let started = Instant::now();
                while !taken(&path).exists() && started.elapsed() < TAKEN_WITHIN {
                    thread::sleep(Duration::from_millis(100));
                }
                thread::sleep(THROUGH_WITHIN);
                // From now on nobody else can use it, and it ends with the terminal.
                master.leave_to_its_terminal();
                let _ = fs::remove_file(taken(&path));
            });
        if started.is_err() {
            let _ = fs::remove_file(under_way(&socket));
            return None;
        }
        Some(Self {
            socket,
            decided,
            left,
        })
    }

    /// Where the terminal's ssh finds it, or `None` when that ssh is to be left as it is.
    pub fn socket(&self) -> Option<&Path> {
        let ours = self.decided.recv_timeout(DECIDED_WITHIN);
        ours.unwrap_or(false).then_some(self.socket.as_path())
    }

    /// The terminal has the command that uses it.
    pub fn leave_to_the_terminal(self) {
        let _ = self.left.send(());
    }

    /// What the terminal's shell does before its ssh: it waits for the sign-in while that is under
    /// way, and says that it takes it. One that failed leaves no socket, and then ssh signs in by
    /// itself, as it does whenever it has to connect again. Nothing is waited for once Ghostex is
    /// gone, nor for longer than a sign-in may take (`gpui_remote_ssh_wait_for_master_login`).
    pub fn in_the_shell(socket: &Path) -> Option<String> {
        let quoted = |path: &Path| {
            let path = path.to_str().filter(|path| !path.contains('\''))?;
            Some(format!("'{path}'"))
        };
        Some(
            "__gx_n=0; while [ ! -S {socket} ] && [ -e {under_way} ] && kill -0 {ghostex} 2>/dev/null \
             && [ \"$__gx_n\" -lt 800 ]; do sleep 0.025; __gx_n=$((__gx_n + 1)); done; \
             [ ! -S {socket} ] || : > {taken};"
                .replace("{ghostex}", &std::process::id().to_string())
                .replace("{socket}", &quoted(socket)?)
                .replace("{taken}", &quoted(&taken(socket))?)
                .replace("{under_way}", &quoted(&under_way(socket))?),
        )
    }
}

fn taken(socket: &Path) -> PathBuf {
    socket.with_extension("taken")
}

fn under_way(socket: &Path) -> PathBuf {
    socket.with_extension("wait")
}

fn sign_in(keeper: &Arc<Keeper>, login: Login, decide: &Sender<bool>) -> Option<Master> {
    let (made_with, sign_ins) = login.made_with()?;
    // A sign-in that may ask the user something is the terminal's own to make, where the question
    // can be read. So is one that just went wrong.
    let quiet = sign_ins == SignIns::Quiet;
    let new_one =
        quiet && !keeper.computer.may_ask(&made_with.login) && !keeper.failed_with(&made_with);
    // What the agent holds isn't part of `made_with`. A spare this sign-in may not have ends here.
    let spare = keeper.take(&made_with).filter(|_| quiet);
    if decide.send(spare.is_some() || new_one).is_err() {
        // The terminal has long begun its own.
        if let Some(spare) = spare {
            keeper.store(spare);
        }
        return None;
    }
    let new_one = new_one.then(|| {
        let keeper = keeper.clone();
        move || keeper.sign_in(&made_with)
    });
    let Some(spare) = spare else {
        return new_one?();
    };
    let (ready, first) = mpsc::channel();
    let patience = (spare.answered_in * 2).clamp(PATIENCE.0, PATIENCE.1);
    let port = keeper.computer.gxserver_port();
    let asked = ready.clone();
    let _ = thread::Builder::new().spawn(move || {
        let answered = spare.master.answers(port, TAKEN_WITHIN);
        asked.send((Whose::Spare, answered.map(|_| spare.master)))
    });
    if let Ok((_, Some(master))) = first.recv_timeout(patience) {
        return Some(master);
    }
    let new_one = new_one?;
    let _ = thread::Builder::new().spawn(move || ready.send((Whose::New, new_one())));
    // Whichever is there first. The other one ends when it finds nobody waiting for it. Once the
    // new one has failed, the terminal's own ssh is not kept waiting for the spare.
    first
        .into_iter()
        .find_map(|(whose, master)| match (whose, master) {
            (Whose::Spare, None) => None,
            (_, master) => Some(master),
        })
        .flatten()
}

enum Whose {
    Spare,
    New,
}
