//! Short desktop probes and cancellable WSL scripts. Drain both outputs during the write,
//! even past the capture limit. A descendant can keep a pipe open after the child exits.

use std::{
    io::{self, Read, Write},
    process::{Child, Command, ExitStatus, Output, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

fn drain(mut pipe: impl Read + Send + 'static, limit: usize) -> JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut bytes = Vec::new();
        pipe.by_ref().take(limit as u64).read_to_end(&mut bytes)?;
        io::copy(&mut pipe, &mut io::sink())?;
        Ok(bytes)
    })
}

pub(crate) fn stop(mut child: Child) {
    let _ = child.kill();
    // Don't block the caller on a failed kill or a process stuck inside the OS.
    if !matches!(child.try_wait(), Ok(Some(_))) {
        let _ = thread::Builder::new().spawn(move || child.wait());
    }
}

fn wait(
    mut child: Child,
    timeout: Option<Duration>,
    cancel: Option<&AtomicBool>,
    pipes_done: impl Fn() -> bool,
) -> io::Result<Option<ExitStatus>> {
    let mut deadline = timeout.map(|limit| Instant::now() + limit);
    let mut status = None;
    loop {
        if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
            if status.is_none() {
                stop(child);
            }
            return Ok(None);
        }
        if status.is_none() {
            match child.try_wait() {
                Ok(Some(exit)) => {
                    status = Some(exit);
                    deadline.get_or_insert_with(|| Instant::now() + Duration::from_secs(3));
                }
                Ok(None) => {}
                Err(error) => {
                    stop(child);
                    return Err(error);
                }
            }
        }
        if status.is_some() && pipes_done() {
            return Ok(status);
        }
        if deadline.is_some_and(|end| Instant::now() >= end) {
            if status.is_none() {
                stop(child);
            }
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn run(
    command: &mut Command,
    input: Option<Vec<u8>>,
    limit: usize,
    timeout: Option<Duration>,
    cancel: Option<&AtomicBool>,
) -> io::Result<Option<Output>> {
    if cancel.is_some_and(|flag| flag.load(Ordering::Acquire)) {
        return Ok(None);
    }
    let mut child = command
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let writer = input
        .zip(child.stdin.take())
        .map(|(bytes, mut pipe)| thread::spawn(move || pipe.write_all(&bytes)));
    let stdout = drain(child.stdout.take().expect("piped stdout"), limit);
    let stderr = drain(child.stderr.take().expect("piped stderr"), limit);
    let Some(status) = wait(child, timeout, cancel, || {
        stdout.is_finished()
            && stderr.is_finished()
            && writer.as_ref().is_none_or(JoinHandle::is_finished)
    })?
    else {
        return Ok(None);
    };
    let failed = |_| io::Error::other("A helper pipe thread stopped unexpectedly.");
    if let Some(writer) = writer
        && status.success()
    {
        writer.join().map_err(failed)??;
    }
    Ok(Some(Output {
        status,
        stdout: stdout.join().map_err(failed)??,
        stderr: stderr.join().map_err(failed)??,
    }))
}

pub(crate) fn timed(
    command: &mut Command,
    input: Option<Vec<u8>>,
    timeout: Duration,
    limit: usize,
) -> io::Result<Output> {
    // Never interpret a truncated path, settings domain or process list as complete.
    let output =
        run(command, input, limit + 1, Some(timeout), None)?.ok_or(io::ErrorKind::Interrupted)?;
    if output.stdout.len() > limit {
        return Err(io::Error::other("The helper returned too much output."));
    }
    Ok(output)
}

#[cfg(any(windows, test))]
pub(crate) fn cancellable(
    command: &mut Command,
    cancel: &AtomicBool,
    limit: usize,
) -> io::Result<Option<Output>> {
    // Go back can take as long as the backup needs. Only explicit cancellation stops it.
    run(command, None, limit, None, Some(cancel))
}

#[cfg(windows)]
pub(crate) fn wait_for_exit(child: Child, timeout: Duration) -> io::Result<ExitStatus> {
    wait(child, Some(timeout), None, || true)?.ok_or_else(|| io::ErrorKind::Interrupted.into())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn settings_copy_can_write_while_both_pipes_are_full() {
        let data = vec![b'a'; 512 * 1024];
        let output = timed(
            Command::new("sh").args(["-c", "head -c 524288 /dev/zero >&2; cat"]),
            Some(data.clone()),
            Duration::from_secs(10),
            data.len(),
        )
        .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, data);
        assert_eq!(output.stderr.len(), data.len());
    }

    #[test]
    fn a_pipe_inherited_after_exit_cannot_hold_up_a_copy() {
        let result = timed(
            Command::new("sh").args(["-c", "sleep 1 &"]),
            None,
            Duration::from_millis(200),
            1024,
        );
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
    }

    #[test]
    fn cancelled_backup_never_starts_the_command() {
        let result = cancellable(
            &mut Command::new("missing-helper"),
            &AtomicBool::new(true),
            1,
        );
        assert!(result.unwrap().is_none());
    }
}
