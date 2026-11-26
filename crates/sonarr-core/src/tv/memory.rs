//! In-memory port implementations, for tests and for wiring before the
//! database layer exists.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Mutex, MutexGuard};

use async_trait::async_trait;

use super::commands::{CommandTrigger, TvCommand};
use super::error::{TvError, TvResult};
use super::events::TvEvent;
use super::ports::{
    AutoTagger, EpisodeStore, RootFolderLookup, SeriesMoveFs, SeriesScanner, SeriesStore,
    SeriesTranslationStore, TagChanges, TvCommandQueue, TvEventSink,
};
use super::series_service::TranslationChanges;
use crate::disk::path_ext::{is_parent_path, path_equals};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{AddSeriesOptions, Episode, Series, SeriesTranslation};

fn lock<T>(mutex: &Mutex<T>) -> TvResult<MutexGuard<'_, T>> {
    mutex
        .lock()
        .map_err(|_| TvError::Port("in-memory store lock poisoned".into()))
}

/// Locks for read-only inspection in tests; recovers a poisoned lock.
fn peek<T: Clone>(mutex: &Mutex<T>) -> T {
    match mutex.lock() {
        Ok(guard) => guard.clone(),
        Err(poisoned) => poisoned.into_inner().clone(),
    }
}

/// In-memory [`SeriesStore`]; ids are assigned from 1.
#[derive(Debug, Default)]
pub struct MemorySeriesStore {
    series: Mutex<BTreeMap<SeriesId, Series>>,
    /// Number of `update` / `update_many` calls (per series updated).
    updates: Mutex<Vec<Series>>,
}

impl MemorySeriesStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A store holding these series as-is (ids kept).
    pub fn with(series: impl IntoIterator<Item = Series>) -> Self {
        let store = Self::new();
        if let Ok(mut map) = store.series.lock() {
            for s in series {
                map.insert(s.id, s);
            }
        }
        store
    }

    /// Snapshot of the stored series.
    pub fn snapshot(&self) -> Vec<Series> {
        peek(&self.series).into_values().collect()
    }

    /// Every series passed to `update` / `update_many`, in call order.
    pub fn updates(&self) -> Vec<Series> {
        peek(&self.updates)
    }
}

#[async_trait]
impl SeriesStore for MemorySeriesStore {
    async fn get(&self, id: SeriesId) -> TvResult<Series> {
        lock(&self.series)?
            .get(&id)
            .cloned()
            .ok_or(TvError::SeriesNotFound(id.get()))
    }

    async fn all(&self) -> TvResult<Vec<Series>> {
        Ok(lock(&self.series)?.values().cloned().collect())
    }

    async fn insert(&self, mut series: Series) -> TvResult<Series> {
        let mut map = lock(&self.series)?;
        let next = map.keys().next_back().map_or(1, |id| id.get() + 1);
        series.id = SeriesId::new(next);
        map.insert(series.id, series.clone());
        Ok(series)
    }

    async fn insert_many(&self, series: Vec<Series>) -> TvResult<Vec<Series>> {
        let mut out = Vec::with_capacity(series.len());
        for s in series {
            out.push(self.insert(s).await?);
        }
        Ok(out)
    }

    async fn update(&self, series: &Series) -> TvResult<()> {
        lock(&self.series)?.insert(series.id, series.clone());
        lock(&self.updates)?.push(series.clone());
        Ok(())
    }

    async fn update_many(&self, series: &[Series]) -> TvResult<()> {
        for s in series {
            self.update(s).await?;
        }
        Ok(())
    }

    async fn set_add_options(
        &self,
        id: SeriesId,
        add_options: Option<AddSeriesOptions>,
    ) -> TvResult<()> {
        let mut map = lock(&self.series)?;
        let series = map.get_mut(&id).ok_or(TvError::SeriesNotFound(id.get()))?;
        series.add_options = add_options;
        Ok(())
    }

    async fn set_pending_paths(&self, series: &[(SeriesId, Option<String>)]) -> TvResult<()> {
        let mut map = lock(&self.series)?;
        for (id, pending) in series {
            if let Some(s) = map.get_mut(id) {
                s.pending_path.clone_from(pending);
            }
        }
        Ok(())
    }
}

/// In-memory [`EpisodeStore`]; ids are assigned from 1.
#[derive(Debug, Default)]
pub struct MemoryEpisodeStore {
    episodes: Mutex<BTreeMap<EpisodeId, Episode>>,
    calls: Mutex<Vec<EpisodeStoreCall>>,
}

/// A recorded mutating call on [`MemoryEpisodeStore`].
#[derive(Debug, Clone, PartialEq)]
pub enum EpisodeStoreCall {
    InsertMany(Vec<Episode>),
    UpdateMany(Vec<Episode>),
    DeleteMany(Vec<EpisodeId>),
    SetMonitoredBySeason {
        series_id: SeriesId,
        season_number: i32,
        monitored: bool,
    },
    SetMonitored {
        ids: Vec<EpisodeId>,
        monitored: bool,
    },
}

impl MemoryEpisodeStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// A store holding these episodes; episodes with id 0 get fresh ids.
    pub fn with(episodes: impl IntoIterator<Item = Episode>) -> Self {
        let store = Self::new();
        if let Ok(mut map) = store.episodes.lock() {
            for mut e in episodes {
                if e.id.get() == 0 {
                    let next = map.keys().next_back().map_or(1, |id| id.get() + 1);
                    e.id = EpisodeId::new(next);
                }
                map.insert(e.id, e);
            }
        }
        store
    }

    pub fn snapshot(&self) -> Vec<Episode> {
        peek(&self.episodes).into_values().collect()
    }

    pub fn calls(&self) -> Vec<EpisodeStoreCall> {
        peek(&self.calls)
    }
}

#[async_trait]
impl EpisodeStore for MemoryEpisodeStore {
    async fn get(&self, id: EpisodeId) -> TvResult<Episode> {
        lock(&self.episodes)?
            .get(&id)
            .cloned()
            .ok_or(TvError::EpisodeNotFound(id.get()))
    }

    async fn get_many(&self, ids: &[EpisodeId]) -> TvResult<Vec<Episode>> {
        let map = lock(&self.episodes)?;
        Ok(ids.iter().filter_map(|id| map.get(id).cloned()).collect())
    }

    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<Episode>> {
        Ok(lock(&self.episodes)?
            .values()
            .filter(|e| e.series_id == series_id)
            .cloned()
            .collect())
    }

    async fn insert_many(&self, episodes: Vec<Episode>) -> TvResult<Vec<Episode>> {
        lock(&self.calls)?.push(EpisodeStoreCall::InsertMany(episodes.clone()));
        let mut map = lock(&self.episodes)?;
        let mut out = Vec::with_capacity(episodes.len());
        for mut e in episodes {
            let next = map.keys().next_back().map_or(1, |id| id.get() + 1);
            e.id = EpisodeId::new(next);
            map.insert(e.id, e.clone());
            out.push(e);
        }
        Ok(out)
    }

    async fn update_many(&self, episodes: &[Episode]) -> TvResult<()> {
        lock(&self.calls)?.push(EpisodeStoreCall::UpdateMany(episodes.to_vec()));
        let mut map = lock(&self.episodes)?;
        for e in episodes {
            map.insert(e.id, e.clone());
        }
        Ok(())
    }

    async fn delete_many(&self, ids: &[EpisodeId]) -> TvResult<()> {
        lock(&self.calls)?.push(EpisodeStoreCall::DeleteMany(ids.to_vec()));
        let mut map = lock(&self.episodes)?;
        for id in ids {
            map.remove(id);
        }
        Ok(())
    }

    async fn set_monitored_by_season(
        &self,
        series_id: SeriesId,
        season_number: i32,
        monitored: bool,
    ) -> TvResult<()> {
        lock(&self.calls)?.push(EpisodeStoreCall::SetMonitoredBySeason {
            series_id,
            season_number,
            monitored,
        });
        for e in lock(&self.episodes)?.values_mut() {
            if e.series_id == series_id && e.season_number == season_number {
                e.monitored = monitored;
            }
        }
        Ok(())
    }

    async fn set_monitored(&self, ids: &[EpisodeId], monitored: bool) -> TvResult<()> {
        lock(&self.calls)?.push(EpisodeStoreCall::SetMonitored {
            ids: ids.to_vec(),
            monitored,
        });
        let mut map = lock(&self.episodes)?;
        for id in ids {
            if let Some(e) = map.get_mut(id) {
                e.monitored = monitored;
            }
        }
        Ok(())
    }
}

/// In-memory [`SeriesTranslationStore`].
#[derive(Debug, Default)]
pub struct MemoryTranslationStore {
    translations: Mutex<BTreeMap<SeriesId, Vec<SeriesTranslation>>>,
}

impl MemoryTranslationStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self, series_id: SeriesId) -> Vec<SeriesTranslation> {
        peek(&self.translations)
            .remove(&series_id)
            .unwrap_or_default()
    }
}

#[async_trait]
impl SeriesTranslationStore for MemoryTranslationStore {
    async fn by_series(&self, series_id: SeriesId) -> TvResult<Vec<SeriesTranslation>> {
        Ok(lock(&self.translations)?
            .get(&series_id)
            .cloned()
            .unwrap_or_default())
    }

    async fn apply(&self, series_id: SeriesId, changes: &TranslationChanges) -> TvResult<()> {
        let mut map = lock(&self.translations)?;
        let list = map.entry(series_id).or_default();
        list.retain(|t| !changes.to_delete.iter().any(|d| d.language == t.language));
        for t in &changes.to_update {
            if let Some(existing) = list.iter_mut().find(|e| e.language == t.language) {
                *existing = t.clone();
            }
        }
        list.extend(changes.to_add.iter().cloned());
        Ok(())
    }
}

/// [`AutoTagger`] returning fixed changes per series id (none otherwise).
#[derive(Debug, Default)]
pub struct FixedAutoTagger {
    changes: Mutex<BTreeMap<SeriesId, TagChanges>>,
    calls: Mutex<Vec<SeriesId>>,
}

impl FixedAutoTagger {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&self, series_id: SeriesId, changes: TagChanges) {
        if let Ok(mut map) = self.changes.lock() {
            map.insert(series_id, changes);
        }
    }

    /// Series ids `tag_changes` was asked about, in order.
    pub fn calls(&self) -> Vec<SeriesId> {
        peek(&self.calls)
    }
}

#[async_trait]
impl AutoTagger for FixedAutoTagger {
    async fn tag_changes(&self, series: &Series) -> TvResult<TagChanges> {
        lock(&self.calls)?.push(series.id);
        Ok(lock(&self.changes)?
            .get(&series.id)
            .cloned()
            .unwrap_or_default())
    }
}

/// Recording [`TvCommandQueue`] with a configurable list of active commands.
#[derive(Debug, Default)]
pub struct RecordingCommandQueue {
    active: Mutex<Vec<TvCommand>>,
    pushed: Mutex<Vec<(TvCommand, CommandTrigger)>>,
}

impl RecordingCommandQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_active(active: Vec<TvCommand>) -> Self {
        Self {
            active: Mutex::new(active),
            pushed: Mutex::default(),
        }
    }

    pub fn pushed(&self) -> Vec<(TvCommand, CommandTrigger)> {
        peek(&self.pushed)
    }
}

#[async_trait]
impl TvCommandQueue for RecordingCommandQueue {
    async fn active(&self) -> TvResult<Vec<TvCommand>> {
        Ok(lock(&self.active)?.clone())
    }

    async fn push(&self, command: TvCommand, trigger: CommandTrigger) -> TvResult<()> {
        lock(&self.pushed)?.push((command, trigger));
        Ok(())
    }
}

/// Recording [`TvEventSink`].
#[derive(Debug, Default)]
pub struct RecordingEventSink {
    events: Mutex<Vec<TvEvent>>,
}

impl RecordingEventSink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn events(&self) -> Vec<TvEvent> {
        peek(&self.events)
    }
}

impl TvEventSink for RecordingEventSink {
    fn publish(&self, event: TvEvent) {
        match self.events.lock() {
            Ok(mut events) => events.push(event),
            Err(poisoned) => poisoned.into_inner().push(event),
        }
    }
}

/// Recording [`SeriesScanner`].
#[derive(Debug, Default)]
pub struct RecordingScanner {
    scanned: Mutex<Vec<SeriesId>>,
}

impl RecordingScanner {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn scanned(&self) -> Vec<SeriesId> {
        peek(&self.scanned)
    }
}

#[async_trait]
impl SeriesScanner for RecordingScanner {
    async fn scan(&self, series: &Series) -> TvResult<()> {
        lock(&self.scanned)?.push(series.id);
        Ok(())
    }
}

/// [`RootFolderLookup`] over a fixed list of root folder paths; the best
/// root folder is the configured folder that is a parent of the path.
#[derive(Debug, Default, Clone)]
pub struct StaticRootFolders {
    pub paths: Vec<String>,
}

#[async_trait]
impl RootFolderLookup for StaticRootFolders {
    async fn best_root_folder_path(&self, path: &str) -> TvResult<Option<String>> {
        Ok(self
            .paths
            .iter()
            .filter(|r| path_equals(r, path) || is_parent_path(r, path))
            .max_by_key(|r| r.len())
            .cloned())
    }

    async fn all_paths(&self) -> TvResult<Vec<String>> {
        Ok(self.paths.clone())
    }
}

/// In-memory [`SeriesMoveFs`]: a set of existing folders and an optional
/// failure for moves.
#[derive(Debug, Default)]
pub struct MemoryMoveFs {
    folders: Mutex<BTreeSet<String>>,
    /// When set, every `move_folder` fails with this message.
    pub fail_moves: Option<String>,
    moves: Mutex<Vec<(String, String)>>,
}

impl MemoryMoveFs {
    pub fn new(folders: impl IntoIterator<Item = String>) -> Self {
        Self {
            folders: Mutex::new(folders.into_iter().collect()),
            ..Default::default()
        }
    }

    /// Makes every `move_folder` fail with `message`.
    pub fn failing_moves(mut self, message: impl Into<String>) -> Self {
        self.fail_moves = Some(message.into());
        self
    }

    pub fn moves(&self) -> Vec<(String, String)> {
        peek(&self.moves)
    }
}

#[async_trait]
impl SeriesMoveFs for MemoryMoveFs {
    async fn folder_exists(&self, path: &str) -> bool {
        peek(&self.folders).contains(path)
    }

    async fn create_folder(&self, path: &str) -> TvResult<()> {
        lock(&self.folders)?.insert(path.to_string());
        Ok(())
    }

    async fn move_folder(&self, source: &str, destination: &str) -> TvResult<()> {
        lock(&self.moves)?.push((source.to_string(), destination.to_string()));
        if let Some(message) = &self.fail_moves {
            return Err(TvError::Port(message.clone()));
        }
        let mut folders = lock(&self.folders)?;
        folders.remove(source);
        folders.insert(destination.to_string());
        Ok(())
    }
}
