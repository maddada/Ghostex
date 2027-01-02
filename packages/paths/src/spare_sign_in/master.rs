//! An ssh that is signed in and takes commands at a socket (`ControlMaster`), from the outside.

use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

/// How long ssh may take to pass a request on to the master, which it asks at its socket only.
const REQUEST_WITHIN: Duration = Duration::from_secs(2);

/// Ends the sign-in when it is dropped.
pub struct Master {
    ssh: String,
    /// `None` once it is left to itself.
    socket: Option<PathBuf>,
}

impl Master {
    /// `socket` is where `ssh` listens as a master.
    pub fn new(ssh: &str, socket: PathBuf) -> Self {
        Self {
            ssh: ssh.to_string(),
            socket: Some(socket),
        }
    }

    /// ssh with nothing but this socket: no config file, and no way to sign in by itself when the
    /// master is gone.
    fn command(&self) -> Option<Command> {
        let socket = self.socket.as_ref()?.to_str()?.replace('%', "%%");
        let mut command = Command::new(&self.ssh);
        command.args(["-F", "/dev/null"]);
        for option in ["BatchMode=yes", "ControlMaster=no", "ProxyCommand=false"] {
            command.args(["-o", option]);
        }
        command.args(["-o", &format!("ControlPath={socket}")]);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        command.stdin(Stdio::null());
        Some(command)
    }

    /// Gives the sign-in another socket, which nothing has used yet.
    pub(super) fn move_to(&mut self, socket: &Path) -> bool {
        let moved = self
            .socket
            .as_ref()
            .is_some_and(|old| fs::rename(old, socket).is_ok());
        if moved {
            self.socket = Some(socket.to_path_buf());
        }
        moved
    }

    /// Whether the other computer still answers over this very connection, and how long that took:
    /// its gxserver at `port` is asked for a sign of life, without the token. `ssh -O check` would
    /// ask nobody but the ssh on this computer.
    pub(super) fn answers(&self, port: u16, within: Duration) -> Option<Duration> {
        let started = Instant::now();
        let mut command = self.command()?;
        command.args(["-W", &format!("127.0.0.1:{port}"), "there"]);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let answered = ask(&mut child, port, within);
        let _ = child.kill();
        let _ = child.wait();
        answered.then(|| started.elapsed())
    }

    /// Nobody else can join from now on, and the connection ends with what uses it.
    pub(super) fn leave_to_its_terminal(mut self) {
        self.request("stop");
        self.socket = None;
    }

    fn request(&self, what: &str) {
        let (Some(socket), Some(mut command)) = (self.socket.clone(), self.command()) else {
            return;
        };
        let Ok(mut child) = command.args(["-O", what, "there"]).spawn() else {
            return;
        };
        // Started here and only waited for there: when Ghostex quits right now, it still goes out.
        let _ = thread::Builder::new()
            .name("ghostex-ssh-request".into())
            .spawn(move || {
                let started = Instant::now();
                while matches!(child.try_wait(), Ok(None)) && started.elapsed() < REQUEST_WITHIN {
                    thread::sleep(Duration::from_millis(10));
                }
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(socket);
            });
    }
}

impl Drop for Master {
    fn drop(&mut self) {
        self.request("exit");
    }
}

fn ask(child: &mut Child, port: u16, within: Duration) -> bool {
    // Kept open until the answer is there: at its end ssh closes the channel.
    let (Some(mut question), Some(mut answer)) = (child.stdin.take(), child.stdout.take()) else {
        return false;
    };
    let request =
        format!("GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    if question.write_all(request.as_bytes()).is_err() {
        return false;
    }
    let (said, heard) = mpsc::channel();
    let reading = thread::Builder::new().spawn(move || {
        let _ = said.send(matches!(answer.read(&mut [0; 16]), Ok(1..)));
    });
    reading.is_ok() && heard.recv_timeout(within).unwrap_or(false)
}

/// Removes what earlier runs left in a folder of sockets: a socket nobody listens at, and the notes
/// beside one. Whatever is in use by now, also by another Ghostex, stays.
#[cfg(unix)]
pub fn clear_leftovers(folder: &Path, older_than: Duration) {
    use std::os::unix::{fs::FileTypeExt as _, net::UnixStream};
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(about) = entry.metadata() else {
            continue;
        };
        let age = about.modified().ok().and_then(|at| at.elapsed().ok());
        if age.is_none_or(|age| age < older_than) {
            continue;
        }
        let of_nobody = match about.file_type() {
            kind if kind.is_socket() => UnixStream::connect(entry.path())
                .is_err_and(|error| error.kind() == std::io::ErrorKind::ConnectionRefused),
            kind => kind.is_file(),
        };
        if of_nobody {
            let _ = fs::remove_file(entry.path());
        }
    }
}
