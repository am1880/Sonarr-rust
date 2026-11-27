//! The `Logs` table of `logs.db` (upstream `DatabaseTarget`), which the
//! UI's System → Events page and `GET /api/v3/log` read.
//!
//! As upstream: every logger at Info and above, the logger name with
//! `NzbDrone.` removed (ours are module names already), the message
//! cleansed of secrets, the time in UTC, the NLog level name. Upstream's
//! target sits behind NLog's `SlowRunningAsyncTargetWrapper` (500 ms
//! between batches); here events are queued (never blocking the caller;
//! the newest are dropped when the queue is full) and a background task
//! inserts them in batches through `LogRepository`.
//!
//! Upstream v4 does not truncate messages or exceptions, and neither does
//! this. Events of `sqlx` are not written: a slow-statement warning about
//! the insert would otherwise produce another insert. Failures to write
//! are reported on stderr, never through `tracing`, for the same reason.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::Utc;
use sonarr_db::repositories::providers::{LogRepository, LogRow};
use tokio::sync::{mpsc, Notify};

use crate::config::LogLevel;

/// Upstream `TimeToSleepBetweenBatches`.
const BATCH_INTERVAL: Duration = Duration::from_millis(500);
const QUEUE_CAPACITY: usize = 10_000;
const MAX_BATCH: usize = 500;
/// How long shutdown waits for queued events to be written.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(3);

struct Sink {
    sender: mpsc::Sender<LogRow>,
    /// Ends the batching pause at shutdown.
    closing: Arc<Notify>,
    writer: tokio::task::JoinHandle<()>,
}

static SINK: RwLock<Option<Sink>> = RwLock::new(None);

/// Whether an event of `target` at `level` goes to the database.
pub(super) fn wanted(target: &str, level: LogLevel) -> bool {
    level >= LogLevel::Info && !target.starts_with("sqlx")
}

/// Queues a row if a database is attached. Never blocks.
pub(super) fn enqueue(logger: &str, level: &str, message: String) {
    let Ok(guard) = SINK.read() else {
        return;
    };
    if let Some(sink) = guard.as_ref() {
        let _ = sink.sender.try_send(LogRow {
            id: 0,
            message,
            time: Utc::now(),
            logger: logger.to_string(),
            exception: None,
            exception_type: None,
            level: level.to_string(),
        });
    }
}

/// Starts writing events to `db` (upstream `DatabaseTarget.Register`).
/// `None` (`LogDbEnabled` false) writes nothing. Needs a tokio runtime.
pub fn attach(db: Option<&sonarr_db::Database>) {
    let Some(db) = db else {
        return;
    };
    let repo = LogRepository::new(db.pool());
    let (sender, receiver) = mpsc::channel(QUEUE_CAPACITY);
    let closing = Arc::new(Notify::new());
    let writer = tokio::spawn(write_batches(repo, receiver, closing.clone()));
    if let Ok(mut guard) = SINK.write() {
        if let Some(old) = guard.replace(Sink {
            sender,
            closing,
            writer,
        }) {
            old.writer.abort();
        }
    }
}

/// Stops queueing and writes what is queued (upstream `UnRegister` on
/// `ApplicationShutdownRequested`). Call before closing the database.
pub async fn detach() {
    let sink = SINK.write().ok().and_then(|mut g| g.take());
    if let Some(Sink {
        sender,
        closing,
        mut writer,
    }) = sink
    {
        drop(sender);
        closing.notify_one();
        if tokio::time::timeout(FLUSH_TIMEOUT, &mut writer)
            .await
            .is_err()
        {
            writer.abort();
        }
    }
}

async fn write_batches(
    repo: LogRepository,
    mut receiver: mpsc::Receiver<LogRow>,
    closing: Arc<Notify>,
) {
    let mut failing = false;
    let mut closed = false;
    while let Some(first) = receiver.recv().await {
        let mut batch = vec![first];
        // Collect for a moment, unless the queue is closing.
        if !closed {
            tokio::select! {
                () = tokio::time::sleep(BATCH_INTERVAL) => {}
                () = closing.notified() => closed = true,
            }
        }
        while batch.len() < MAX_BATCH {
            match receiver.try_recv() {
                Ok(row) => batch.push(row),
                Err(_) => break,
            }
        }
        match repo.insert_many(&mut batch).await {
            Ok(()) => failing = false,
            Err(e) if !failing => {
                failing = true;
                eprintln!("Unable to save log event to database: {e}");
            }
            Err(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_like_upstream() {
        assert!(wanted("sonarr::Bootstrap", LogLevel::Info));
        assert!(wanted("hyper::proto", LogLevel::Warn));
        assert!(!wanted("sonarr::Bootstrap", LogLevel::Debug));
        assert!(!wanted("sqlx::query", LogLevel::Warn));
    }
}
