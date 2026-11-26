//! Port of upstream `Notifications/MediaServerUpdateQueue.cs`: batches
//! library updates per media server so that several events arriving while a
//! refresh is running are folded into the next refresh.
//!
//! Shared by the Plex, Emby / Jellyfin and Kodi notifications.

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use crate::{NotifyError, SeriesInfo};

/// A series waiting for a library update, with the distinct infos queued
/// for it (upstream `UpdateQueueItem`).
#[derive(Debug, Clone)]
pub(crate) struct UpdateQueueItem<T> {
    pub series: SeriesInfo,
    pub info: Vec<T>,
}

#[derive(Debug)]
struct Queue<T> {
    /// Pending items in insertion order, one per series id.
    pending: Vec<UpdateQueueItem<T>>,
    refreshing: bool,
}

impl<T> Default for Queue<T> {
    fn default() -> Self {
        Self {
            pending: Vec::new(),
            refreshing: false,
        }
    }
}

fn lock<V>(m: &Mutex<V>) -> MutexGuard<'_, V> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Per-server update queues, keyed by an identifier (the server address).
#[derive(Debug)]
pub(crate) struct MediaServerUpdateQueue<T> {
    queues: Mutex<HashMap<String, Arc<Mutex<Queue<T>>>>>,
}

impl<T> Default for MediaServerUpdateQueue<T> {
    fn default() -> Self {
        Self {
            queues: Mutex::new(HashMap::new()),
        }
    }
}

/// Clears the `refreshing` flag when processing ends, including when the
/// processing future is dropped part-way.
struct RefreshGuard<T> {
    queue: Arc<Mutex<Queue<T>>>,
}

impl<T> Drop for RefreshGuard<T> {
    fn drop(&mut self) {
        lock(&self.queue).refreshing = false;
    }
}

impl<T: PartialEq + Clone> MediaServerUpdateQueue<T> {
    /// Queues `series` with `info` (upstream `Add`).
    pub(crate) fn add(&self, identifier: &str, series: &SeriesInfo, info: T) {
        let queue = {
            let mut queues = lock(&self.queues);
            Arc::clone(queues.entry(identifier.to_string()).or_default())
        };
        let mut queue = lock(&queue);
        if let Some(item) = queue.pending.iter_mut().find(|i| i.series.id == series.id) {
            item.series = series.clone();
            if !item.info.contains(&info) {
                item.info.push(info);
            }
        } else {
            queue.pending.push(UpdateQueueItem {
                series: series.clone(),
                info: vec![info],
            });
        }
    }

    /// Runs `update` on batches of pending items until the queue is empty
    /// (upstream `ProcessQueue`). Returns immediately when another caller
    /// is already processing this queue: that caller picks up the items.
    pub(crate) async fn process<F, Fut>(
        &self,
        identifier: &str,
        mut update: F,
    ) -> Result<(), NotifyError>
    where
        F: FnMut(Vec<UpdateQueueItem<T>>) -> Fut,
        Fut: Future<Output = Result<(), NotifyError>>,
    {
        let Some(queue) = lock(&self.queues).get(identifier).cloned() else {
            return Ok(());
        };

        {
            let mut q = lock(&queue);
            if q.refreshing {
                return Ok(());
            }
            q.refreshing = true;
        }
        let _guard = RefreshGuard {
            queue: Arc::clone(&queue),
        };

        loop {
            let items = {
                let mut q = lock(&queue);
                if q.pending.is_empty() {
                    return Ok(());
                }
                std::mem::take(&mut q.pending)
            };
            update(items).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(id: i32) -> SeriesInfo {
        SeriesInfo {
            id,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn batches_and_dedupes() {
        let queue = MediaServerUpdateQueue::<bool>::default();
        queue.add("host", &series(1), false);
        queue.add("host", &series(1), true);
        queue.add("host", &series(1), true);
        queue.add("host", &series(2), false);

        let mut seen = Vec::new();
        queue
            .process("host", |items| {
                seen.push(items);
                async { Ok(()) }
            })
            .await
            .unwrap();

        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].len(), 2);
        assert_eq!(seen[0][0].info, vec![false, true]);

        // Queue is drained and not stuck refreshing.
        queue.add("host", &series(3), false);
        let mut count = 0;
        queue
            .process("host", |items| {
                count += items.len();
                async { Ok(()) }
            })
            .await
            .unwrap();
        assert_eq!(count, 1);
    }

    #[tokio::test]
    async fn error_resets_refreshing() {
        let queue = MediaServerUpdateQueue::<bool>::default();
        queue.add("h", &series(1), false);
        let result = queue
            .process("h", |_| async { Err(NotifyError::Other("boom".into())) })
            .await;
        assert!(result.is_err());
        queue.add("h", &series(1), false);
        let mut called = false;
        queue
            .process("h", |_| {
                called = true;
                async { Ok(()) }
            })
            .await
            .unwrap();
        assert!(called);
    }

    #[tokio::test]
    async fn unknown_identifier_is_noop() {
        let queue = MediaServerUpdateQueue::<bool>::default();
        queue
            .process("nope", |_| async { panic!("not called") })
            .await
            .unwrap();
    }
}
