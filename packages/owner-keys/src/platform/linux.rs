//! Linux: the Secret Service (oo7) and polkit's password prompt.

use std::process::Command;

use super::SERVICE;
use crate::{KeyError, Presence};

fn attributes(account: &str) -> [(&'static str, &str); 2] {
    [("application", SERVICE), ("ghostex-key", account)]
}

/// Bound for non-interactive Secret Service D-Bus calls (`Keyring::new`, `search_items`,
/// `secret`, `create_item`) so a wedged keyring daemon fails cleanly instead of hanging forever.
const KEYRING_RPC_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

/// Generous bound for interactive keyring/item `unlock()` calls, which can open a GNOME Keyring or
/// KWallet password dialog (sometimes behind another window on Wayland/Hyprland).
const KEYRING_UNLOCK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(120);

struct TimerGuard {
    done: Option<std::sync::mpsc::SyncSender<()>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl Drop for TimerGuard {
    fn drop(&mut self) {
        // Disconnect the channel first so the timer thread wakes immediately and exits.
        self.done.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// Races `future` against `timeout` inside the caller's executor so a timeout cancels and drops
/// `future` synchronously before returning — never leaving an orphaned D-Bus write or leaked thread
/// behind after an error.
async fn await_with_timeout<T, E: std::fmt::Display>(
    timeout: std::time::Duration,
    future: impl std::future::Future<Output = Result<T, E>>,
) -> Result<T, KeyError> {
    let (cancel_tx, cancel_rx) = futures::channel::oneshot::channel::<()>();
    let (done_tx, done_rx) = std::sync::mpsc::sync_channel::<()>(1);
    let handle = std::thread::Builder::new()
        .name("ghostex-keyring-timeout".to_string())
        .spawn(move || {
            if matches!(
                done_rx.recv_timeout(timeout),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                let _ = cancel_tx.send(());
            }
        })
        .map_err(|error| KeyError::KeyStore(error.to_string()))?;
    let timer_guard = TimerGuard {
        done: Some(done_tx),
        handle: Some(handle),
    };
    let result = {
        futures::pin_mut!(future);
        futures::pin_mut!(cancel_rx);
        match futures::future::select(future, cancel_rx).await {
            futures::future::Either::Left((outcome, _)) => {
                outcome.map_err(|error| KeyError::KeyStore(error.to_string()))
            }
            futures::future::Either::Right((_, _)) => {
                Err(KeyError::KeyStore("Keyring did not answer in time.".into()))
            }
        }
    };
    drop(timer_guard);
    result
}

pub(crate) fn read_secret(account: &str) -> Result<Option<Vec<u8>>, KeyError> {
    futures::executor::block_on(async {
        let keyring = await_with_timeout(KEYRING_RPC_TIMEOUT, oo7::Keyring::new()).await?;
        await_with_timeout(KEYRING_UNLOCK_TIMEOUT, keyring.unlock()).await?;
        for item in await_with_timeout(
            KEYRING_RPC_TIMEOUT,
            keyring.search_items(&attributes(account)),
        )
        .await?
        {
            await_with_timeout(KEYRING_UNLOCK_TIMEOUT, item.unlock()).await?;
            let secret = await_with_timeout(KEYRING_RPC_TIMEOUT, item.secret()).await?;
            if !secret.is_empty() {
                return Ok(Some(secret.to_vec()));
            }
        }
        Ok(None)
    })
}

pub(crate) fn write_secret(account: &str, secret: &[u8]) -> Result<(), KeyError> {
    futures::executor::block_on(async {
        let keyring = await_with_timeout(KEYRING_RPC_TIMEOUT, oo7::Keyring::new()).await?;
        await_with_timeout(KEYRING_UNLOCK_TIMEOUT, keyring.unlock()).await?;
        await_with_timeout(
            KEYRING_RPC_TIMEOUT,
            keyring.create_item("Ghostex key", &attributes(account), secret, true),
        )
        .await
    })
}

/*
CDXC:Security 2026-11-08 WHY:
polkit asks for the system password. pkcheck checks an action for a subject and lets the desktop's polkit agent show its prompt; the subject is the short-lived pkcheck process itself (--process $$ under exec), so polkit's "keep" cache for org.freedesktop.policykit.exec never lets a second approval through without a prompt. A Ghostex-owned polkit action with its own message needs a policy file installed as root, which the AppImage can't do.
*/
pub(crate) fn confirm_presence(_reason: &str) -> Result<Presence, KeyError> {
    let status = Command::new("sh")
        .arg("-c")
        .arg("exec pkcheck --action-id org.freedesktop.policykit.exec --process $$ --allow-user-interaction")
        .status()
        .map_err(|error| KeyError::PresenceUnavailable(format!("pkcheck: {error}")))?;
    match status.code() {
        Some(0) => Ok(Presence::Polkit),
        // 1: not authorized, 2: the challenge was dismissed.
        Some(1) | Some(2) => Err(KeyError::Cancelled),
        Some(code) => Err(KeyError::PresenceUnavailable(format!(
            "no polkit agent answered (pkcheck exit {code})"
        ))),
        None => Err(KeyError::Cancelled),
    }
}

/// CDXC:AgentProviders 2026-11-30 WHY:
/// Antigravity's private profile needs to know whether a program started from this process can keep a sign-in in the desktop's keyring (server/src/acp/antigravity_profile.rs `keyring_problem`). Opening a Secret Service session is the same first step every keyring client takes, and it asks the user nothing (no unlock, no item read). A service that does not answer within three seconds counts as unreachable: the caller refuses instead of waiting.
pub(crate) fn secret_service_reachable() -> bool {
    futures::executor::block_on(await_with_timeout(
        std::time::Duration::from_secs(3),
        oo7::dbus::Service::new(),
    ))
    .is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };

    struct DropFlag(Arc<AtomicBool>);

    impl Drop for DropFlag {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn timeout_cancels_and_drops_pending_future_before_returning() {
        let dropped = Arc::new(AtomicBool::new(false));
        let ran_after_timeout = Arc::new(AtomicBool::new(false));
        let dropped_flag = DropFlag(Arc::clone(&dropped));
        let ran_flag = Arc::clone(&ran_after_timeout);

        let result: Result<(), KeyError> = futures::executor::block_on(async move {
            await_with_timeout(std::time::Duration::from_millis(30), async move {
                let _guard = dropped_flag;
                futures::future::pending::<Result<(), &'static str>>().await
            })
            .await?;
            ran_flag.store(true, Ordering::SeqCst);
            Ok(())
        });

        assert!(matches!(result, Err(KeyError::KeyStore(_))));
        assert!(
            dropped.load(Ordering::SeqCst),
            "pending future must be dropped before returning timeout error"
        );
        assert!(
            !ran_after_timeout.load(Ordering::SeqCst),
            "subsequent write step must never run after unlock timeout"
        );
    }

    #[test]
    fn ready_future_returns_without_waiting_for_timeout() {
        let started = std::time::Instant::now();
        let result = futures::executor::block_on(await_with_timeout(
            std::time::Duration::from_secs(30),
            async { Ok::<_, &'static str>(42usize) },
        ));
        assert_eq!(result.expect("ready future should succeed"), 42);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
    }
}
