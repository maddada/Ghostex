//! A typed operation's command whose output is read as it arrives, for the worktree setup
//! command: each line goes to the setup card's tail (`worktree_setup_progress.rs`) while the
//! command runs, and the answer is the same as [`super::values::run_process_command`]'s.

use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::values::{
    finish_command_output, spawn_process_command, timed_out_output, CommandOutput, ProcessCommand,
    TypedOperationContext, TypedOperationError, TYPED_OPERATION_STDERR_LIMIT_BYTES,
    TYPED_OPERATION_STDOUT_LIMIT_BYTES, TYPED_OPERATION_TIMEOUT_MS,
};

type LineSink = Arc<dyn Fn(&str) + Send + Sync>;

/// Reads `pipe` to its end: every line goes to `on_line`, and the bytes are kept up to one past
/// `limit` (enough for the answer to say the stream passed it).
fn read_lines<R>(pipe: Option<R>, limit: usize, on_line: LineSink) -> JoinHandle<Vec<u8>>
where
    R: AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let mut kept = Vec::new();
        let Some(mut pipe) = pipe else {
            return kept;
        };
        let mut line = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let read = match pipe.read(&mut chunk).await {
                Ok(0) | Err(_) => break,
                Ok(read) => read,
            };
            let room = (limit + 1).saturating_sub(kept.len());
            kept.extend_from_slice(&chunk[..read.min(room)]);
            for &byte in &chunk[..read] {
                // A progress bar redraws its line with `\r`: each redraw counts as the latest line.
                if byte == b'\n' || byte == b'\r' {
                    if !line.is_empty() {
                        on_line(&String::from_utf8_lossy(&line));
                        line.clear();
                    }
                } else if line.len() < 4096 {
                    line.push(byte);
                }
            }
        }
        if !line.is_empty() {
            on_line(&String::from_utf8_lossy(&line));
        }
        kept
    })
}

/// [`super::values::run_process_command`] with each output line handed to `on_line` as it is
/// printed. No stdin: the setup command reads none.
pub(crate) async fn run_process_command_with_live_output(
    command: &ProcessCommand,
    context: &TypedOperationContext,
    on_line: LineSink,
) -> Result<CommandOutput, TypedOperationError> {
    let limit = Duration::from_millis(TYPED_OPERATION_TIMEOUT_MS);
    let mut child = spawn_process_command(command, context)?;
    let stdout = read_lines(
        child.stdout.take(),
        TYPED_OPERATION_STDOUT_LIMIT_BYTES,
        on_line.clone(),
    );
    let stderr = read_lines(
        child.stderr.take(),
        TYPED_OPERATION_STDERR_LIMIT_BYTES,
        on_line,
    );
    let status = match timeout(limit, child.wait()).await {
        Ok(Ok(status)) => status,
        Ok(Err(error)) => {
            return Err(TypedOperationError::dependency_unavailable(format!(
                "Typed operation command failed: {error}"
            )))
        }
        Err(_) => {
            let _ = child.start_kill();
            return Ok(timed_out_output(limit.as_millis() as u64));
        }
    };
    // A process the command left running in the background may still hold the pipes open: the
    // answer does not wait on it for long.
    let drain = Duration::from_secs(5);
    let stdout = timeout(drain, stdout)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    let stderr = timeout(drain, stderr)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    Ok(finish_command_output(
        command,
        &stdout,
        &stderr,
        status.code(),
    ))
}
