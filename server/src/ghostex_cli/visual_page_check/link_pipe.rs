//! The DevTools link on macOS and Linux: `--remote-debugging-pipe`, where the browser reads
//! commands from its file descriptor 3 and answers on 4, each message ended by a zero byte.

use std::{
    io::{BufRead, BufReader, PipeWriter, Read, Write},
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::Path,
    process::{Child, Command},
    sync::mpsc,
    time::{Duration, Instant},
};

/// A message larger than this ends the link; dense pages at double density can reach tens of MB.
const MESSAGE_MAX_BYTES: u64 = 128 * 1024 * 1024;

pub(super) struct Link {
    commands: PipeWriter,
    answers: mpsc::Receiver<Vec<u8>>,
}

impl Link {
    pub(super) fn start(
        mut command: Command,
        _profile: &Path,
        _deadline: Instant,
    ) -> Result<(Child, Link), String> {
        let text = |error: std::io::Error| error.to_string();
        let (browser_reads, commands) = std::io::pipe().map_err(text)?;
        let (answers, browser_writes) = std::io::pipe().map_err(text)?;
        let (reads, writes) = (browser_reads.as_raw_fd(), browser_writes.as_raw_fd());
        command.arg("--remote-debugging-pipe").process_group(0);
        // SAFETY: only async-signal-safe calls between fork and exec. The pipe ends are first
        // copied above 4, so putting one in place cannot close the other.
        unsafe {
            command.pre_exec(move || {
                let high_reads = libc::fcntl(reads, libc::F_DUPFD_CLOEXEC, 5);
                let high_writes = libc::fcntl(writes, libc::F_DUPFD_CLOEXEC, 5);
                if high_reads < 0
                    || high_writes < 0
                    || libc::dup2(high_reads, 3) < 0
                    || libc::dup2(high_writes, 4) < 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(text)?;
        drop((browser_reads, browser_writes));
        let (sender, receiver) = mpsc::sync_channel(16);
        let reader = std::thread::Builder::new()
            .name("gx-page-check".to_string())
            .spawn(move || {
                let mut answers = BufReader::new(answers);
                loop {
                    let mut message = Vec::new();
                    let read = answers
                        .by_ref()
                        .take(MESSAGE_MAX_BYTES)
                        .read_until(0, &mut message);
                    if read.is_err() || message.pop() != Some(0) || sender.send(message).is_err() {
                        return;
                    }
                }
            });
        let link = Link {
            commands,
            answers: receiver,
        };
        match reader {
            Ok(_) => Ok((child, link)),
            Err(error) => {
                let mut child = child;
                let _ = child.kill();
                let _ = child.wait();
                Err(error.to_string())
            }
        }
    }

    pub(super) fn send(&mut self, message: &str) -> Result<(), String> {
        self.commands
            .write_all(message.as_bytes())
            .and_then(|()| self.commands.write_all(&[0]))
            .map_err(|error| error.to_string())
    }

    /// The next message, or `None` when none came in time.
    pub(super) fn receive(&mut self, wait: Duration) -> Result<Option<Vec<u8>>, String> {
        match self.answers.recv_timeout(wait) {
            Ok(message) => Ok(Some(message)),
            Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err("it ended".to_string()),
        }
    }
}
