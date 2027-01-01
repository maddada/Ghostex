use std::{
    fs,
    os::unix::{fs::PermissionsExt, net::UnixListener},
    path::{Path, PathBuf},
    process::Command,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use super::{
    clear_leftovers,
    sign_ins::{meant, sign_ins, SignIns},
    Computer, HandOver, Keeper, Login, Master, Refused, Times,
};
use crate::network_change::NetworkWatch;

/// Stands in for ssh: says what `-G` is to say, answers `-W` unless the file `dead` is there, and
/// writes down every `-O`.
const SSH: &str = r#"#!/bin/sh
here="${0%/*}"
for one in "$@"; do case "$one" in ControlPath=*) socket="${one#ControlPath=}" ;; esac; done
case " $* " in
*" -G "*) cat "$here/config" ;;
*" -W "*) [ -S "$socket" ] || exit 255; [ ! -e "$here/dead" ] || exec sleep 20; echo "HTTP/1.1 200 OK"; cat >/dev/null ;;
*" -O exit "*) echo "exit" >> "$here/log" ;;
*" -O stop "*) echo "stop" >> "$here/log" ;;
*) [ -S "$socket" ] && echo "through the socket" || echo "signs in by itself" ;;
esac
"#;

struct Lab {
    folder: PathBuf,
    login: Mutex<Option<Login>>,
    signed_in: AtomicUsize,
    moved: AtomicBool,
    silent: AtomicBool,
    refuses: AtomicBool,
    asks: AtomicBool,
}

struct There(Arc<Lab>);

impl Computer for There {
    fn login(&self) -> Option<Login> {
        self.0.login.lock().unwrap().clone()
    }
    fn new_socket(&self) -> Option<PathBuf> {
        static MADE: AtomicUsize = AtomicUsize::new(0);
        Some(
            self.0
                .folder
                .join(format!("s{}", MADE.fetch_add(1, SeqCst))),
        )
    }
    fn sign_in(&self, login: &Login, socket: &Path) -> Result<Master, Refused> {
        self.0.signed_in.fetch_add(1, SeqCst);
        if self.0.refuses.load(SeqCst) {
            return Err(Refused::ForGood);
        }
        drop(UnixListener::bind(socket).unwrap());
        Ok(Master::new(&login.ssh, socket.to_path_buf()))
    }
    fn may_ask(&self, _login: &Login) -> bool {
        self.0.asks.load(SeqCst)
    }
    fn answers(&self, _link: u16) -> bool {
        !self.0.silent.load(SeqCst)
    }
    fn gxserver_port(&self) -> u16 {
        58744
    }
    fn moved(&self, _watch: &mut NetworkWatch, _every: Duration) -> bool {
        self.0.moved.swap(false, SeqCst)
    }
}

impl Lab {
    fn new(name: &str) -> (Arc<Self>, Arc<Keeper>) {
        let folder = std::env::temp_dir().join(format!("gx-spare-{}-{name}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("ssh"), SSH).unwrap();
        fs::set_permissions(folder.join("ssh"), fs::Permissions::from_mode(0o700)).unwrap();
        let agent = "#!/bin/sh\nexec cat \"${0%/*}/agent\"\n";
        fs::write(folder.join("ssh-add"), agent).unwrap();
        fs::set_permissions(folder.join("ssh-add"), fs::Permissions::from_mode(0o700)).unwrap();
        // Another test that starts a program just now can still hold a file written here open.
        for program in ["ssh", "ssh-add"] {
            soon("the stand-in can be started", || {
                let started = Command::new(folder.join(program)).output();
                !started.is_err_and(|error| error.kind() == std::io::ErrorKind::ExecutableFileBusy)
            });
        }
        fs::write(folder.join("config"), "controlpath none\n").unwrap();
        fs::write(folder.join("key"), "one").unwrap();
        let login = Login {
            ssh: folder.join("ssh").display().to_string(),
            options: Vec::new(),
            target: vec![
                "-i".into(),
                folder.join("key").display().to_string(),
                "me@there".into(),
            ],
            passwords: 0,
        };
        let lab = Arc::new(Self {
            folder,
            login: Mutex::new(Some(login)),
            signed_in: AtomicUsize::new(0),
            moved: AtomicBool::new(false),
            silent: AtomicBool::new(false),
            refuses: AtomicBool::new(false),
            asks: AtomicBool::new(false),
        });
        let keeper = Keeper::new(
            Box::new(There(lab.clone())),
            Times {
                look_every: Duration::from_millis(10),
                after_connect: Duration::ZERO,
                after_taken: Duration::from_millis(300),
                after_made: Duration::from_millis(300),
                ..Times::default()
            },
        );
        (lab, keeper)
    }

    fn ended(&self) -> usize {
        let log = fs::read_to_string(self.folder.join("log")).unwrap_or_default();
        log.matches("exit").count()
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

fn soon(what: &str, mut is: impl FnMut() -> bool) {
    let started = Instant::now();
    while !is() {
        assert!(started.elapsed() < Duration::from_secs(10), "{what}");
        thread::sleep(Duration::from_millis(5));
    }
}

/// Waits until a spare is ready, without taking it.
fn ready(lab: &Lab, keeper: &Arc<Keeper>, made: usize) {
    soon("a spare is made", || lab.signed_in.load(SeqCst) >= made);
    soon("it is kept", || keeper.has_spare());
}

/// The sign-in a click gets: its socket once it is there, or `None` when ssh is left alone.
fn click(keeper: &Arc<Keeper>) -> Option<(HandOver, bool)> {
    let login = keeper.computer.login().unwrap();
    let hand_over = HandOver::start(keeper.clone(), login).unwrap();
    let socket = hand_over.socket()?.to_path_buf();
    soon("the wait ends", || !socket.with_extension("wait").exists());
    Some((hand_over, socket.exists()))
}

#[test]
fn a_spare_goes_to_one_terminal_only() {
    let (lab, keeper) = Lab::new("one");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    let (first, first_there) = click(&keeper).unwrap();
    assert_eq!(lab.signed_in.load(SeqCst), 1, "it took the spare");
    let (second, second_there) = click(&keeper).unwrap();
    assert_eq!(lab.signed_in.load(SeqCst), 2, "the second signs in anew");
    assert!(first_there && second_there);
    assert_ne!(first.socket, second.socket);
    // And the next one is made by itself.
    ready(&lab, &keeper, 3);
    // A terminal that isn't opened after all leaves nothing behind.
    drop(first);
    soon("the first one ends", || lab.ended() == 1);
}

#[test]
fn a_spare_is_thrown_away_when_anything_changes() {
    type Change = fn(&Lab, &Arc<Keeper>);
    let changes: [(&str, Change); 7] = [
        ("moved", |lab, _| lab.moved.store(true, SeqCst)),
        ("password", |lab, _| {
            lab.login.lock().unwrap().as_mut().unwrap().passwords += 1;
        }),
        ("settings", |lab, _| {
            lab.login.lock().unwrap().as_mut().unwrap().target[2] = "you@there".into();
        }),
        ("removed", |lab, _| *lab.login.lock().unwrap() = None),
        ("key", |lab, _| {
            fs::write(lab.folder.join("key"), "two").unwrap()
        }),
        ("silent", |_, keeper| keeper.throw_away()),
        ("gone", |_, keeper| {
            drop(keeper.link_is_gone(1).expect("it was the last one"))
        }),
    ];
    for (name, change) in changes {
        let (lab, keeper) = Lab::new(name);
        keeper.link_is_up(1);
        ready(&lab, &keeper, 1);
        change(&lab, &keeper);
        soon(name, || lab.ended() == 1);
        if matches!(name, "removed" | "gone") {
            keeper.want();
            thread::sleep(Duration::from_millis(500));
            assert_eq!(lab.signed_in.load(SeqCst), 1, "{name}: no other is made");
        }
    }
}

#[test]
fn a_change_a_moment_before_the_click_counts_too() {
    let (lab, keeper) = Lab::new("now");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    lab.login.lock().unwrap().as_mut().unwrap().passwords += 1;
    let (_click, there) = click(&keeper).unwrap();
    assert!(there);
    assert_eq!(lab.signed_in.load(SeqCst), 2);
}

#[test]
fn a_spare_made_with_another_ssh_config_is_not_used() {
    let (lab, keeper) = Lab::new("config");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    // One that is included from anywhere: only ssh itself knows about it.
    fs::write(lab.folder.join("config"), "hostname elsewhere\n").unwrap();
    let (_click, there) = click(&keeper).unwrap();
    assert!(there);
    assert_eq!(lab.signed_in.load(SeqCst), 2);
}

#[test]
fn a_spare_ends_when_the_agent_has_a_touched_key_by_then() {
    let (lab, keeper) = Lab::new("added");
    fs::write(lab.folder.join("config"), "identityagent /run/agent\n").unwrap();
    fs::write(lab.folder.join("agent"), "ssh-ed25519 AAAA me\n").unwrap();
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    let keys = "ssh-ed25519 AAAA me\nsk-ssh-ed25519@openssh.com AAAA me\n";
    fs::write(lab.folder.join("agent"), keys).unwrap();
    assert!(click(&keeper).is_none(), "the terminal's ssh asks for it");
    soon("the spare ends", || lab.ended() == 1);
    thread::sleep(Duration::from_millis(500));
    assert!(!keeper.has_spare());
    assert_eq!(lab.signed_in.load(SeqCst), 1, "no other is made");
}

#[test]
fn an_unused_spare_ends() {
    let (lab, _) = Lab::new("unused");
    let keeper = Keeper::new(
        Box::new(There(lab.clone())),
        Times {
            unused_for: Duration::from_millis(400),
            look_every: Duration::from_millis(10),
            after_connect: Duration::ZERO,
            ..Times::default()
        },
    );
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    soon("it ends", || lab.ended() == 1);
    assert!(!keeper.has_spare());
}

#[test]
fn a_spare_that_does_not_answer_does_not_hold_a_click_up() {
    let (lab, keeper) = Lab::new("dead");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    fs::write(lab.folder.join("dead"), "").unwrap();
    let started = Instant::now();
    let (_click, there) = click(&keeper).unwrap();
    assert!(there);
    assert_eq!(lab.signed_in.load(SeqCst), 2);
    assert!(started.elapsed() < Duration::from_secs(3));
}

#[test]
fn a_refused_sign_in_is_not_tried_again() {
    let (lab, keeper) = Lab::new("refused");
    lab.refuses.store(true, SeqCst);
    keeper.link_is_up(1);
    soon("it tries once", || lab.signed_in.load(SeqCst) == 1);
    keeper.want();
    thread::sleep(Duration::from_millis(700));
    assert!(click(&keeper).is_none(), "the terminal's ssh says why");
    assert_eq!(lab.signed_in.load(SeqCst), 1);
    // With another key it may work again.
    fs::write(lab.folder.join("key"), "two").unwrap();
    lab.refuses.store(false, SeqCst);
    assert!(click(&keeper).unwrap().1);
}

#[test]
fn a_click_that_did_not_wait_leaves_the_spare_there() {
    let (lab, keeper) = Lab::new("late");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    let login = keeper.computer.login().unwrap();
    // The answer to the request was an error, or the ssh config took too long to read.
    drop(HandOver::start(keeper.clone(), login).unwrap());
    thread::sleep(Duration::from_millis(200));
    soon("it is still there", || keeper.has_spare());
    assert_eq!((lab.signed_in.load(SeqCst), lab.ended()), (1, 0));
}

#[test]
fn a_refused_click_waits_for_no_dead_spare() {
    let (lab, keeper) = Lab::new("both");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    fs::write(lab.folder.join("dead"), "").unwrap();
    lab.refuses.store(true, SeqCst);
    let started = Instant::now();
    assert!(!click(&keeper).unwrap().1);
    assert!(started.elapsed() < Duration::from_secs(3));
    thread::sleep(Duration::from_millis(700));
    assert_eq!(lab.signed_in.load(SeqCst), 2, "nor is it tried beside");
}

#[test]
fn the_sign_in_of_the_connect_becomes_the_spare() {
    let (lab, _) = Lab::new("offered");
    let times = Times {
        look_every: Duration::from_millis(10),
        ..Times::default()
    };
    let keeper = Keeper::new(Box::new(There(lab.clone())), times);
    let there = There(lab.clone());
    let offer = |since| {
        let (login, socket) = (there.login().unwrap(), there.new_socket().unwrap());
        drop(UnixListener::bind(&socket).unwrap());
        keeper.offer(login.clone(), since, Master::new(&login.ssh, socket));
    };
    // Not for a computer that isn't connected.
    offer(SystemTime::now());
    soon("it ends", || lab.ended() == 1);
    keeper.link_is_up(1);
    // Nor one that began before the key was changed.
    let began = SystemTime::now();
    fs::write(lab.folder.join("key"), "two").unwrap();
    offer(began);
    soon("it ends too", || lab.ended() == 2);
    thread::sleep(Duration::from_millis(100));
    offer(SystemTime::now());
    soon("it is kept", || keeper.has_spare());
    // And never two.
    offer(SystemTime::now());
    soon("the other ends", || lab.ended() == 3);
    assert_eq!(lab.signed_in.load(SeqCst), 0);
}

#[test]
fn nothing_that_may_ask_the_user_is_done_without_a_click() {
    for (name, config) in [
        ("token", "pkcs11provider /usr/lib/token.so\n"),
        ("jump", "proxyjump other.example\n"),
        ("proxy", "proxycommand asks %h\n"),
        ("shared", "controlpath /home/me/.ssh/s-%C\n"),
    ] {
        let (lab, keeper) = Lab::new(name);
        fs::write(lab.folder.join("config"), config).unwrap();
        keeper.link_is_up(1);
        thread::sleep(Duration::from_millis(400));
        assert!(click(&keeper).is_none(), "the terminal's ssh is left alone");
        assert_eq!(lab.signed_in.load(SeqCst), 0);
        // The connect's own one doesn't wait for a terminal either.
        let there = There(lab.clone());
        let (login, socket) = (there.login().unwrap(), there.new_socket().unwrap());
        drop(UnixListener::bind(&socket).unwrap());
        let master = Master::new(&login.ssh, socket);
        keeper.offer(login, SystemTime::now(), master);
        soon("it ends", || lab.ended() == 1);
        assert!(!keeper.has_spare());
    }
    let (lab, keeper) = Lab::new("touched");
    fs::write(lab.folder.join("config"), "identityagent /run/agent\n").unwrap();
    let keys = "ssh-ed25519 AAAA me\nsk-ssh-ed25519@openssh.com AAAA me\n";
    fs::write(lab.folder.join("agent"), keys).unwrap();
    keeper.link_is_up(1);
    thread::sleep(Duration::from_millis(400));
    assert!(click(&keeper).is_none());
    assert_eq!(lab.signed_in.load(SeqCst), 0);
    // An agent that doesn't answer.
    fs::remove_file(lab.folder.join("agent")).unwrap();
    let pipe = Command::new("mkfifo")
        .arg(lab.folder.join("agent"))
        .status();
    assert!(pipe.unwrap().success());
    let login = keeper.computer.login().unwrap();
    assert_eq!(login.made_with().unwrap().1, SignIns::Asks);
    // One without keys, and none at all.
    fs::remove_file(lab.folder.join("agent")).unwrap();
    assert_eq!(login.made_with().unwrap().1, SignIns::Quiet);
    fs::write(lab.folder.join("config"), "identityagent none\n").unwrap();
    assert_eq!(login.made_with().unwrap().1, SignIns::Quiet);
    let (lab, keeper) = Lab::new("locked");
    lab.asks.store(true, SeqCst);
    keeper.link_is_up(1);
    thread::sleep(Duration::from_millis(400));
    assert!(click(&keeper).is_none());
    assert_eq!(lab.signed_in.load(SeqCst), 0);
    let none = |_: &Path| None;
    let quiet = "identityagent SSH_AUTH_SOCK\nidentityfile ~/.ssh/id_ed25519\ncontrolpath none\n";
    let of = |config: &str, agent: Option<&str>| sign_ins(config, agent, none, |_| None);
    assert_eq!(of(quiet, None), SignIns::Quiet);
    assert_eq!(of(quiet, Some("/tmp/ssh-x/agent.1")), SignIns::Quiet);
    assert_eq!(
        of(quiet, Some("/home/me/.1password/agent.sock")),
        SignIns::Asks
    );
    let own = "identityagent /run/user/1000/gnupg/S.gpg-agent.ssh\n";
    assert_eq!(of(own, None), SignIns::Asks);
    let touched = |_: &Path| Some("sk-ssh-ed25519@openssh.com AAAA me".to_string());
    assert_eq!(sign_ins(quiet, None, touched, |_| None), SignIns::Asks);
    // A key file without its `.pub`: two on a security key, one with a passphrase, and a usual one.
    for (start, says) in [
        ("b3BlbnNzaC1rZXktdjEAAAAACmFlczI1Ni1jdHIAAAAGYmNyeXB0AAAAGAAAABACAgICAgICAgICAgICAgICAAAAGAAAAAEAAABKAAAAGnNrLXNzaC1lZDI1NTE5QG9wZW5zc2guY29tAAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAAAABHNzaDo=", SignIns::Asks),
        ("b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAUgAAACJzay1lY2RzYS1zaGEyLW5pc3RwMjU2QG9wZW5zc2guY29tAAAAIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAAAABHNzaDo=", SignIns::Asks),
        ("b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZWQyNTUxOQAAACABAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQ==", SignIns::Quiet),
    ] {
        let key = |path: &Path| {
            let own = path.extension().is_none();
            own.then(|| format!("-----BEGIN {} PRIVATE KEY-----\n{start}\n", "OPENSSH"))
        };
        assert_eq!(sign_ins(quiet, None, key, |_| None), says);
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap());
    assert_eq!(meant("$HOME"), home);
    for key in ["~/.ssh/key", "%d/.ssh/key", "${HOME}/.ssh/key"] {
        assert_eq!(meant(key), home.join(".ssh/key"));
    }
    // The system's own agent address, led to another program's.
    let link = |_: &Path| Some(PathBuf::from("/Users/me/x.com.1password/t/agent.sock"));
    let system = Some("/private/tmp/com.apple.launchd.x/Listeners");
    assert_eq!(sign_ins(quiet, system, none, link), SignIns::Asks);
    for way in ["proxyjump touched.example\n", "proxycommand asks %h\n"] {
        assert_eq!(of(way, None), SignIns::MayAsk);
    }
}

#[test]
fn the_terminals_shell_waits_only_for_what_is_under_way() {
    let (lab, _) = Lab::new("shell");
    let ghostex = format!("kill -0 {} ", std::process::id());
    let run = |socket: &Path, other: &str| {
        let wait = HandOver::in_the_shell(socket).unwrap();
        assert!(wait.contains(&ghostex));
        let wait = wait.replace(&ghostex, other);
        let path = format!("{}:/usr/bin:/bin", lab.folder.display());
        let ssh = format!("{wait} ssh -o ControlPath={} there", socket.display());
        let mut shell = Command::new("/bin/bash");
        let output = shell.args(["-c", &ssh]).env("PATH", path).output();
        String::from_utf8(output.unwrap().stdout).unwrap()
    };
    let socket = lab.folder.join("s");
    let taken = socket.with_extension("taken");
    // One that failed: no socket, and nothing to wait for.
    assert_eq!(run(&socket, &ghostex), "signs in by itself\n");
    // One whose Ghostex is gone.
    fs::write(socket.with_extension("wait"), "").unwrap();
    let started = Instant::now();
    assert_eq!(run(&socket, "false "), "signs in by itself\n");
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!taken.exists());
    // One that is still under way.
    let late = socket.clone();
    let signs_in = thread::spawn(move || {
        thread::sleep(Duration::from_millis(300));
        drop(UnixListener::bind(late).unwrap());
    });
    assert_eq!(run(&socket, &ghostex), "through the socket\n");
    signs_in.join().unwrap();
    assert!(taken.exists());
}

#[test]
fn a_taken_sign_in_is_shut_for_everybody_else() {
    let (lab, keeper) = Lab::new("taken");
    keeper.link_is_up(1);
    ready(&lab, &keeper, 1);
    let (hand_over, _) = click(&keeper).unwrap();
    let socket = hand_over.socket.clone();
    fs::write(socket.with_extension("taken"), "").unwrap();
    hand_over.leave_to_the_terminal();
    soon("nobody else can use it", || !socket.exists());
    soon("no note is left", || {
        !socket.with_extension("taken").exists()
    });
    let log = fs::read_to_string(lab.folder.join("log")).unwrap();
    assert_eq!(log, "stop\n", "and it doesn't end under the terminal");
}

#[test]
fn only_what_nobody_uses_is_cleared_away() {
    let (lab, _) = Lab::new("leftovers");
    let folder = lab.folder.join("sockets");
    fs::create_dir(&folder).unwrap();
    let in_use = UnixListener::bind(folder.join("used")).unwrap();
    drop(UnixListener::bind(folder.join("old")).unwrap());
    fs::write(folder.join("old.wait"), "").unwrap();
    clear_leftovers(&folder, Duration::from_secs(600));
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 3, "too young");
    clear_leftovers(&folder, Duration::ZERO);
    let left: Vec<_> = fs::read_dir(&folder).unwrap().flatten().collect();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].file_name(), "used");
    drop(in_use);
}
