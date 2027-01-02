//! What a sign-in to a computer needs, whether one may be made without a click, and whether
//! anything it was made with has changed.

use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, SystemTime},
};

/// How long `ssh -G` and `ssh-add -L` may take. They only read, unless the config runs programs.
const READ_WITHIN: Duration = Duration::from_secs(3);

/// How the app signs in to a computer. Two that are equal lead to the same account there, in the
/// same way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Login {
    pub ssh: String,
    pub options: Vec<String>,
    /// The key file, port and address.
    pub target: Vec<String>,
    /// Counts the changes of saved passwords.
    pub passwords: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SignIns {
    Quiet,
    /// Nothing says whether it asks the user for something or has each sign-in confirmed: it gets
    /// there by a jump host or a proxy program, or the agent has a key. Only a click makes one, in
    /// the terminal's pane, where the question can be read, and none is kept.
    MayAsk,
    /// The user confirms each one, by a touch, a PIN or an approval. None is kept, or the next
    /// terminal would open without that.
    Asks,
    /// The user's own ssh config shares the connections to this computer already.
    SharedByTheUser,
}

/// Everything a sign-in is made with. Another one says that something has changed since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MadeWith {
    pub(super) login: Login,
    /// What ssh reads out of all its config files for this computer.
    config: u64,
    keys: Vec<PathBuf>,
    files: Files,
}

/// The keys and the ssh config as files: a value that changes with any of them, and the time of
/// the last change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Files {
    all: u64,
    newest: SystemTime,
}

impl Login {
    /// Starts one ssh, which connects to nothing. `None` when it says nothing.
    pub(super) fn made_with(&self) -> Option<(MadeWith, SignIns)> {
        let config = self.config()?;
        let agent = std::env::var("SSH_AUTH_SOCK").ok();
        let sign_ins = sign_ins(
            &config,
            agent.as_deref(),
            |path| fs::read_to_string(path).ok(),
            |path| fs::canonicalize(path).ok(),
        );
        let sign_ins = match sign_ins {
            SignIns::Quiet if self.agent_has_keys(&config, agent) => SignIns::MayAsk,
            other => other,
        };
        let mut hasher = DefaultHasher::new();
        config.hash(&mut hasher);
        let mut keys: Vec<PathBuf> = values(&config, "identityfile")
            .chain(values(&config, "certificatefile"))
            .map(meant)
            .collect();
        if let Some(own) = self.target.iter().position(|one| one == "-i") {
            keys.extend(self.target.get(own + 1).map(PathBuf::from));
        }
        let files = Files::now(&keys);
        let made_with = MadeWith {
            login: self.clone(),
            config: hasher.finish(),
            keys,
            files,
        };
        Some((made_with, sign_ins))
    }

    /// A key that has to be touched can be in the agent alone, without a file, and one that has to be
    /// confirmed each time (`ssh-add -c`) looks like every other there.
    fn agent_has_keys(&self, config: &str, usual: Option<String>) -> bool {
        let Some(agent) = agent(config, usual.as_deref()) else {
            return false;
        };
        let mut command = Command::new(Path::new(&self.ssh).with_file_name("ssh-add"));
        command.arg("-L").env("SSH_AUTH_SOCK", meant(agent));
        // One that isn't there or has no keys fails. One that doesn't answer may be asking the user.
        said_by(command).is_none_or(|(fine, _)| fine)
    }

    fn config(&self) -> Option<String> {
        let mut command = Command::new(&self.ssh);
        command.arg("-G").args(&self.options).args(&self.target);
        said_by(command)
            .filter(|(fine, _)| *fine)
            .map(|(_, config)| config)
    }
}

/// Whether a program that only reads was fine, and what it said. `None` if it can't be started or
/// takes too long.
fn said_by(mut command: Command) -> Option<(bool, String)> {
    command.stdin(Stdio::null()).stderr(Stdio::null());
    let mut child = command.stdout(Stdio::piped()).spawn().ok()?;
    let (said, heard) = mpsc::channel();
    if let Some(mut output) = child.stdout.take() {
        let _ = thread::Builder::new()
            .spawn(move || said.send(std::io::read_to_string(&mut output).unwrap_or_default()));
    }
    let all = heard.recv_timeout(READ_WITHIN);
    if all.is_err() {
        let _ = child.kill();
    }
    let fine = child.wait().is_ok_and(|status| status.success());
    all.ok().map(|all| (fine, all))
}

impl MadeWith {
    /// Without starting a program, so an ssh config outside `~/.ssh` isn't looked at.
    pub(super) fn files_are_the_same(&self) -> bool {
        Files::now(&self.keys) == self.files
    }

    /// Whether the files were already like this at `then`.
    pub(super) fn files_are_older_than(&self, then: SystemTime) -> bool {
        // The clock of the file system runs a few milliseconds late.
        self.files.newest + Duration::from_millis(50) < then
    }
}

impl Files {
    fn now(keys: &[PathBuf]) -> Self {
        let mut files = vec![PathBuf::from("/etc/ssh/ssh_config")];
        files.extend(keys.iter().cloned());
        below(Path::new("/etc/ssh/ssh_config.d"), 1, &mut files);
        if let Some(home) = std::env::var_os("HOME") {
            below(&PathBuf::from(home).join(".ssh"), 4, &mut files);
        }
        files.sort();
        files.dedup();
        let mut hasher = DefaultHasher::new();
        let mut newest = SystemTime::UNIX_EPOCH;
        for file in files {
            // ssh itself writes there whenever it meets a computer.
            let known_hosts = file
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("known_hosts"));
            let Some(about) = fs::metadata(&file).ok().filter(|_| !known_hosts) else {
                continue;
            };
            if about.is_file() {
                let (which, changed) = version(&about);
                (file, which, changed).hash(&mut hasher);
                newest = newest.max(changed);
            }
        }
        Self {
            all: hasher.finish(),
            newest,
        }
    }
}

/// The files in `folder` and in what is below it, `deep` folders down.
fn below(folder: &Path, deep: usize, files: &mut Vec<PathBuf>) {
    const AT_MOST: usize = 2_000;
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        if files.len() >= AT_MOST {
            return;
        }
        match entry.file_type() {
            Ok(kind) if kind.is_dir() && deep > 1 => below(&entry.path(), deep - 1, files),
            Ok(kind) if !kind.is_dir() => files.push(entry.path()),
            _ => {}
        }
    }
}

/// The file ssh means: `ssh -G` leaves `~`, `%d`, `$NAME` and `${NAME}` as they were written.
pub(super) fn meant(file: &str) -> PathBuf {
    let set = |name: &str| std::env::var(name).unwrap_or_default();
    if let Some(name) = file.strip_prefix('$').filter(|name| !name.starts_with('{')) {
        return PathBuf::from(set(name));
    }
    let mut parts = file.split("${");
    let mut path = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (name, rest) = part.split_once('}').unwrap_or((part, ""));
        path += &set(name);
        path += rest;
    }
    let path = path.replace("%d", &set("HOME"));
    match path.strip_prefix("~/") {
        Some(below) => PathBuf::from(set("HOME")).join(below),
        None => PathBuf::from(path),
    }
}

/// What `config` says about `name`, as often as it says something.
fn values<'a>(config: &'a str, name: &'a str) -> impl Iterator<Item = &'a str> {
    config
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(move |(key, _)| *key == name)
        .map(|(_, value)| value.trim())
        .filter(|value| !value.is_empty())
}

/// Another one for every write and for every other file in its place, also when that keeps the
/// old time and length.
#[cfg(unix)]
fn version(about: &fs::Metadata) -> (u64, SystemTime) {
    use std::os::unix::fs::MetadataExt as _;
    let seconds = Duration::from_secs(about.ctime().try_into().unwrap_or_default());
    let rest = Duration::from_nanos(about.ctime_nsec().try_into().unwrap_or_default());
    (about.ino(), SystemTime::UNIX_EPOCH + seconds + rest)
}

#[cfg(not(unix))]
fn version(about: &fs::Metadata) -> (u64, SystemTime) {
    let changed = about.modified().unwrap_or(SystemTime::UNIX_EPOCH);
    (about.len(), changed)
}

/// Agents that may ask the user before they sign.
const ASKING_AGENTS: [&str; 9] = [
    "1password",
    "bitwarden",
    "gpg-agent",
    "keepassxc",
    "krypton",
    "proton",
    "secretive",
    "strongbox",
    "yubikey",
];

/// The agent ssh asks: the config's own one or `usual`, the SSH_AUTH_SOCK of this app.
fn agent<'a>(config: &'a str, usual: Option<&'a str>) -> Option<&'a str> {
    match values(config, "identityagent").next() {
        Some("none") => None,
        Some(own) if own != "SSH_AUTH_SOCK" => Some(own),
        _ => usual,
    }
}

/// What a private key's own file says about it, for one whose `.pub` is missing. Its public part
/// comes first and needs no passphrase.
fn is_on_a_security_key(key: &str) -> bool {
    let (_, body) = key
        .split_once("-----BEGIN OPENSSH PRIVATE KEY-----")
        .unwrap_or_default();
    let (mut start, mut bits, mut held) = (Vec::new(), 0_u32, 0);
    for one in body
        .bytes()
        .filter(|one| !one.is_ascii_whitespace())
        .take(400)
    {
        let value = match one {
            b'A'..=b'Z' => one - b'A',
            b'a'..=b'z' => one - b'a' + 26,
            b'0'..=b'9' => one - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => break,
        };
        bits = (bits << 6 | u32::from(value)) & 0xffff;
        held += 6;
        if held >= 8 {
            held -= 8;
            start.push((bits >> held) as u8);
        }
    }
    let start = String::from_utf8_lossy(&start);
    start.contains("sk-ssh-ed25519@") || start.contains("sk-ecdsa-sha2-")
}

/// `config` is what `ssh -G` says, `agent` the SSH_AUTH_SOCK of this app. The keys
/// in that agent are looked at beside it ([`Login::made_with`]).
pub(super) fn sign_ins(
    config: &str,
    agent: Option<&str>,
    read: impl Fn(&Path) -> Option<String>,
    leads_to: impl Fn(&Path) -> Option<PathBuf>,
) -> SignIns {
    let set = |name| values(config, name).any(|value| value != "none");
    if set("controlpath") {
        return SignIns::SharedByTheUser;
    }
    // The one the system names can be a link to another program's.
    let agent_asks = self::agent(config, agent).map(meant).is_some_and(|agent| {
        [leads_to(&agent), Some(agent)]
            .into_iter()
            .flatten()
            .map(|path| path.to_string_lossy().to_lowercase())
            .any(|path| ASKING_AGENTS.iter().any(|one| path.contains(one)))
    });
    let key_asks = values(config, "identityfile").map(meant).any(|file| {
        // A key on a security key that has to be touched: `sk-ssh-ed25519@openssh.com …`.
        read(&PathBuf::from(format!("{}.pub", file.display())))
            .is_some_and(|public| public.starts_with("sk-"))
            || read(&file).is_some_and(|key| is_on_a_security_key(&key))
            || (file.to_string_lossy().ends_with("_sk") && file.exists())
    });
    // The computer on the way and the program that leads there sign in by rules of their own, which
    // aren't looked at: a key that is touched only for the way isn't seen. So none is kept there.
    let way_asks = set("proxyjump") || set("proxycommand");
    if agent_asks || key_asks || set("pkcs11provider") {
        SignIns::Asks
    } else if way_asks {
        SignIns::MayAsk
    } else {
        SignIns::Quiet
    }
}
