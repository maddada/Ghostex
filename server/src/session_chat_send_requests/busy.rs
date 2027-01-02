//! Only the send ledger may be retried here. A send itself has effects outside SQLite.

use super::*;
use crate::logging::{GxserverLogInput, GxserverLogger, LogLevel};
use std::time::Instant;

pub(super) struct Failure {
    pub(super) error: DomainStateError,
    operation: &'static str,
    busy: bool,
}

fn busy(error: &rusqlite::Error) -> bool {
    error.sqlite_error_code() == Some(rusqlite::ErrorCode::DatabaseBusy)
}

impl Failure {
    pub(super) fn sql(operation: &'static str) -> impl FnOnce(rusqlite::Error) -> Self {
        move |error| Self {
            operation,
            busy: busy(&error),
            error: sql_error(error),
        }
    }

    pub(super) fn open(error: anyhow::Error) -> Self {
        Self {
            operation: "open",
            busy: error.downcast_ref::<rusqlite::Error>().is_some_and(busy),
            error: internal_error(error),
        }
    }
}

impl From<DomainStateError> for Failure {
    fn from(error: DomainStateError) -> Self {
        Self {
            error,
            busy: false,
            operation: "refused",
        }
    }
}

/// CDXC:SessionChat 2027-01-02 DECISION:
/// A busy database must let the same message through once it is free. Keep its id reserved across
/// waits, including after delivery when only the receipt may be retried. A client disconnect must
/// not abandon the claim or start another delivery.
impl Attempt {
    pub(super) async fn ledger<T: Send + 'static>(
        mut self,
        mut step: impl Fn(&Self, &Connection) -> Result<T, Failure> + Send + 'static,
    ) -> Result<(Self, T), DomainStateError> {
        // Leave room for reads on the shared pool even when dozens of chats hit one writer.
        // Only a single SQLite step holds a permit. The agent never runs under it.
        static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(4);
        let start = Instant::now();
        let mut last_notice = None;
        loop {
            let permit = SLOTS
                .acquire()
                .await
                .expect("ledger semaphore is never closed");
            let (attempt, work, result) = crate::server::blocking_section(move || {
                let _permit = permit;
                let result = open_gxserver_database(&self.paths)
                    .map_err(Failure::open)
                    .and_then(|db| step(&self, &db));
                (self, step, result)
            })
            .await;
            self = attempt;
            step = work;
            match result {
                Ok(value) => return Ok((self, value)),
                Err(failure) if failure.busy => {
                    if last_notice.is_none_or(|at: Instant| at.elapsed() >= Duration::from_secs(30))
                    {
                        last_notice = Some(Instant::now());
                        let paths = self.paths.clone();
                        let operation = failure.operation;
                        let elapsed = start.elapsed();
                        crate::server::blocking_section(move || {
                            let _ = GxserverLogger::new(paths).log(GxserverLogInput {
                                level: LogLevel::Warn,
                                event: "sessionChatLedgerBusy".into(),
                                server_id: None,
                                request_id: None,
                                client: None,
                                error: None,
                                duration_ms: Some(elapsed.as_millis()),
                                details: Some(
                                    json!({"operation": operation, "processRole": "gxserver"}),
                                ),
                            });
                        })
                        .await;
                    }
                    // A busy snapshot can fail without invoking SQLite's busy callback.
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                Err(failure) => return Err(failure.error),
            }
        }
    }
}
