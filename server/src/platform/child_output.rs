//! Reading what a child program prints without keeping a thread of the shared pool waiting for it.

use std::{io, process::Output};

use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::{Child, ChildStderr, ChildStdout},
};

/// A child's output pipe as Tokio hands it over.
pub(crate) trait ChildPipe: AsyncRead + Unpin + Send + 'static {
    #[cfg(windows)]
    fn into_handle(self) -> io::Result<std::os::windows::io::OwnedHandle>;
}

impl ChildPipe for ChildStdout {
    #[cfg(windows)]
    fn into_handle(self) -> io::Result<std::os::windows::io::OwnedHandle> {
        self.into_owned_handle()
    }
}

impl ChildPipe for ChildStderr {
    #[cfg(windows)]
    fn into_handle(self) -> io::Result<std::os::windows::io::OwnedHandle> {
        self.into_owned_handle()
    }
}

/// `pipe`, read without holding a thread while the child prints nothing. Call it before the first
/// read of `pipe`.
///
/// CDXC:ServerDaemon 2026-12-31 WHY:
/// On Windows Tokio reads a child's output with a blocking read on the runtime's shared blocking pool, so every quiet child kept open holds one of its 48 threads. One `wmx watch-title` per open terminal took all of them at about 50 terminals: chat reads and sends then waited for minutes in every project while the server still called itself healthy (GitHub #3570). A larger pool only moves that number. Rust opens our end of a child's pipe for overlapped I/O (std's `From<OwnedHandle> for ChildStdout` asks for that too), so the same handle is read through Tokio's named pipe type, which waits on the I/O driver and needs no thread.
#[cfg(windows)]
pub(crate) fn without_thread<P: ChildPipe>(
    pipe: P,
) -> io::Result<tokio::net::windows::named_pipe::NamedPipeServer> {
    use std::os::windows::io::IntoRawHandle;

    let handle = pipe.into_handle()?.into_raw_handle();
    // SAFETY: `into_raw_handle` gave up the only owner of this pipe handle.
    unsafe { tokio::net::windows::named_pipe::NamedPipeServer::from_raw_handle(handle) }
}

/// `pipe` itself: Tokio already waits for a child's output on the I/O driver here.
#[cfg(not(windows))]
pub(crate) fn without_thread<P: ChildPipe>(pipe: P) -> io::Result<P> {
    Ok(pipe)
}

/// `Child::wait_with_output` over `without_thread`: dropping it at a time limit lets go of the pipes
/// at once, even while something the child started still holds them open.
pub(crate) async fn wait_with_output(mut child: Child) -> io::Result<Output> {
    async fn read_all<P: ChildPipe>(pipe: Option<P>) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        if let Some(pipe) = pipe {
            without_thread(pipe)?.read_to_end(&mut bytes).await?;
        }
        Ok(bytes)
    }

    let stdout = read_all(child.stdout.take());
    let stderr = read_all(child.stderr.take());
    let (status, stdout, stderr) = tokio::try_join!(child.wait(), stdout, stderr)?;
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use std::{process::Stdio, time::Duration};

    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command,
    };

    use super::*;

    const POOL: usize = 4;
    const WATCHERS: usize = POOL * 3;

    /// Prints one line, then stays open and quiet, as `watch-title` does for an idle terminal.
    fn quiet_child() -> Child {
        #[cfg(windows)]
        let mut command = {
            let mut command = Command::new("cmd");
            command.raw_arg("/d /c \"echo title& ping -n 60 127.0.0.1 >nul 2>nul\"");
            command
        };
        #[cfg(not(windows))]
        let mut command = {
            let mut command = Command::new("sh");
            command.args(["-c", "echo title; exec sleep 60"]);
            command
        };
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .expect("start a quiet child")
    }

    fn small_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .max_blocking_threads(POOL)
            .enable_all()
            .build()
            .unwrap()
    }

    async fn pool_answers_within(limit: Duration) -> bool {
        tokio::time::timeout(limit, tokio::task::spawn_blocking(|| ()))
            .await
            .is_ok()
    }

    /// Three times as many quiet children as pool threads, each with a read waiting, leave the
    /// pool free, and each reader still gets its lines and its end.
    #[test]
    fn quiet_children_leave_the_blocking_pool_free() {
        let runtime = small_runtime();
        runtime.block_on(async {
            let mut readers = tokio::task::JoinSet::new();
            let (started, mut all_started) = tokio::sync::mpsc::channel(WATCHERS);
            let (stop, _) = tokio::sync::broadcast::channel::<()>(1);
            for _ in 0..WATCHERS {
                let started = started.clone();
                let mut stop = stop.subscribe();
                readers.spawn(async move {
                    let mut child = quiet_child();
                    let pipe = without_thread(child.stdout.take().unwrap()).unwrap();
                    let mut lines = BufReader::new(pipe).lines();
                    let first = lines.next_line().await.unwrap();
                    assert_eq!(first.as_deref().map(str::trim), Some("title"));
                    started.send(()).await.unwrap();
                    tokio::select! {
                        line = lines.next_line() => panic!("a quiet child ended early: {line:?}"),
                        _ = stop.recv() => {}
                    }
                });
            }
            for _ in 0..WATCHERS {
                tokio::time::timeout(Duration::from_secs(30), all_started.recv())
                    .await
                    .expect("every watcher reads its first line")
                    .unwrap();
            }
            // Every reader is back in a read that finds nothing.
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert!(pool_answers_within(Duration::from_secs(5)).await);
            stop.send(()).unwrap();
            while let Some(reader) = readers.join_next().await {
                reader.unwrap();
            }
        });
        runtime.shutdown_background();
    }

    /// The fault itself, so the test above can't pass for another reason: Tokio's own reads of
    /// the same children take the whole pool.
    #[cfg(windows)]
    #[test]
    fn tokios_own_child_reads_fill_the_pool_on_windows() {
        let runtime = small_runtime();
        runtime.block_on(async {
            let mut readers = tokio::task::JoinSet::new();
            for _ in 0..WATCHERS {
                readers.spawn(async {
                    let mut child = quiet_child();
                    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
                    while let Ok(Some(_)) = lines.next_line().await {}
                });
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert!(!pool_answers_within(Duration::from_secs(2)).await);
            readers.shutdown().await;
        });
        runtime.shutdown_background();
    }

    #[test]
    fn the_whole_output_and_the_exit_code_arrive() {
        let runtime = small_runtime();
        let output = runtime.block_on(async {
            #[cfg(windows)]
            let mut command = {
                let mut command = Command::new("cmd");
                command.raw_arg(
                    "/d /c \"(for /l %i in (1,1,3000) do @echo line %i)& echo problem 1>&2& exit 3\"",
                );
                command
            };
            #[cfg(not(windows))]
            let mut command = {
                let mut command = Command::new("sh");
                command.args([
                    "-c",
                    "i=1; while [ $i -le 3000 ]; do echo line $i; i=$((i+1)); done; echo problem >&2; exit 3",
                ]);
                command
            };
            let child = command
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap();
            wait_with_output(child).await.unwrap()
        });
        assert_eq!(output.status.code(), Some(3));
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.lines().count(), 3000);
        assert_eq!(stdout.lines().last().map(str::trim), Some("line 3000"));
        assert_eq!(String::from_utf8(output.stderr).unwrap().trim(), "problem");
        runtime.shutdown_background();
    }
}
