//! Blocklist (upstream `Blocklisting/BlocklistService.cs` and
//! `Parser/ReleaseComparer.cs`).

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use sonarr_db::encoding::Json;
use sonarr_db::repositories::media::{
    BlocklistFilter, BlocklistRepository, BlocklistRow, Page, PagingSpec,
};

use super::error::ActivityResult;
use super::history::DownloadFailed;
use super::mapping::{
    data_get, language_ids, languages_from_ids, quality_from_db, quality_to_db, series_from_row,
};
use crate::app::AppContext;
use crate::decision::ports::{BlocklistLookup, PortResult};
use crate::ids::{EpisodeId, SeriesId};
use crate::models::{
    DownloadProtocol, IndexerFlags, Language, QualityModel, ReleaseInfo, ReleaseType,
    RemoteEpisode, Series,
};

/// A `Blocklist` entry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BlocklistItem {
    pub id: i32,
    pub series_id: SeriesId,
    pub episode_ids: Vec<EpisodeId>,
    pub source_title: String,
    pub quality: QualityModel,
    pub date: DateTime<Utc>,
    pub published_date: Option<DateTime<Utc>>,
    pub size: Option<i64>,
    pub protocol: DownloadProtocol,
    pub indexer: Option<String>,
    pub indexer_flags: IndexerFlags,
    pub release_type: ReleaseType,
    pub message: Option<String>,
    pub torrent_info_hash: Option<String>,
    pub languages: Vec<Language>,
    pub source: Option<String>,
}

/// A blocklist entry with its series (paged listing).
#[derive(Debug, Clone, PartialEq)]
pub struct BlocklistWithSeries {
    pub item: BlocklistItem,
    pub series: Series,
}

/// Stored row → model.
pub fn blocklist_from_row(r: &BlocklistRow) -> BlocklistItem {
    BlocklistItem {
        id: r.id,
        series_id: SeriesId::new(r.series_id),
        episode_ids: r.episode_ids.0.iter().map(|i| EpisodeId::new(*i)).collect(),
        source_title: r.source_title.clone(),
        quality: quality_from_db(&r.quality.0),
        date: r.date,
        published_date: r.published_date,
        size: r.size,
        protocol: DownloadProtocol::from_i32(r.protocol).unwrap_or_default(),
        indexer: r.indexer.clone(),
        indexer_flags: IndexerFlags(r.indexer_flags),
        release_type: ReleaseType::from_i32(r.release_type).unwrap_or_default(),
        message: r.message.clone(),
        torrent_info_hash: r.torrent_info_hash.clone(),
        languages: languages_from_ids(&r.languages.0),
        source: r.source.clone(),
    }
}

fn blocklist_to_row(b: &BlocklistItem) -> BlocklistRow {
    BlocklistRow {
        id: b.id,
        series_id: b.series_id.get(),
        episode_ids: Json(b.episode_ids.iter().map(|i| i.get()).collect()),
        source_title: b.source_title.clone(),
        quality: Json(quality_to_db(&b.quality)),
        date: b.date,
        published_date: b.published_date,
        size: b.size,
        protocol: b.protocol.as_i32(),
        indexer: b.indexer.clone(),
        message: b.message.clone(),
        torrent_info_hash: b.torrent_info_hash.clone(),
        languages: Json(language_ids(&b.languages)),
        indexer_flags: b.indexer_flags.bits(),
        release_type: b.release_type.as_i32(),
        source: b.source.clone(),
    }
}

/// `ReleaseComparer.HasSameIndexer`: an entry without indexer matches any.
fn has_same_indexer(item: &BlocklistItem, indexer: &str) -> bool {
    match item.indexer.as_deref() {
        None => true,
        Some(i) if i.trim().is_empty() => true,
        Some(i) => i.to_lowercase() == indexer.to_lowercase(),
    }
}

/// `ReleaseComparer.SameNzb`.
pub fn same_nzb(item: &BlocklistItem, release: &ReleaseInfo) -> bool {
    has_same_indexer(item, &release.indexer) && item.published_date == Some(release.publish_date)
}

/// `ReleaseComparer.SameTorrent`.
pub fn same_torrent(item: &BlocklistItem, release: &ReleaseInfo) -> bool {
    match release.info_hash.as_deref() {
        Some(hash) if !hash.trim().is_empty() => item
            .torrent_info_hash
            .as_deref()
            .is_some_and(|h| h.to_lowercase() == hash.to_lowercase()),
        _ => has_same_indexer(item, &release.indexer),
    }
}

/// Blocklist service (`IBlocklistService`).
#[derive(Debug, Clone)]
pub struct BlocklistService {
    repo: BlocklistRepository,
}

impl BlocklistService {
    pub fn new(ctx: &AppContext) -> Self {
        Self {
            repo: BlocklistRepository::new(ctx.main_db().pool()),
        }
    }

    /// `Blocklisted(seriesId, release)`.
    pub async fn blocklisted(
        &self,
        series_id: SeriesId,
        release: &ReleaseInfo,
    ) -> ActivityResult<bool> {
        let sid = series_id.get();
        if release.download_protocol == DownloadProtocol::Torrent {
            if let Some(hash) = release
                .info_hash
                .as_deref()
                .filter(|h| !h.trim().is_empty())
            {
                let rows = self
                    .repo
                    .blocklisted_by_torrent_info_hash(sid, hash)
                    .await?;
                return Ok(rows
                    .iter()
                    .map(blocklist_from_row)
                    .any(|b| same_torrent(&b, release)));
            }
            let rows = self.repo.blocklisted_by_title(sid, &release.title).await?;
            return Ok(rows
                .iter()
                .map(blocklist_from_row)
                .filter(|b| b.protocol == DownloadProtocol::Torrent)
                .any(|b| same_torrent(&b, release)));
        }
        let rows = self.repo.blocklisted_by_title(sid, &release.title).await?;
        Ok(rows
            .iter()
            .map(blocklist_from_row)
            .filter(|b| b.protocol == DownloadProtocol::Usenet)
            .any(|b| same_nzb(&b, release)))
    }

    /// `BlocklistedTorrentHash(seriesId, hash)`.
    pub async fn blocklisted_torrent_hash(
        &self,
        series_id: SeriesId,
        hash: &str,
    ) -> ActivityResult<bool> {
        let rows = self
            .repo
            .blocklisted_by_torrent_info_hash(series_id.get(), hash)
            .await?;
        Ok(rows.iter().any(|b| {
            b.torrent_info_hash
                .as_deref()
                .is_some_and(|h| h.to_lowercase() == hash.to_lowercase())
        }))
    }

    /// `Paged` with the controller's filters.
    pub async fn paged(
        &self,
        spec: &PagingSpec,
        filter: &BlocklistFilter,
    ) -> ActivityResult<Page<BlocklistWithSeries>> {
        let page = self.repo.get_paged_filtered(spec, filter).await?;
        Ok(Page {
            page: page.page,
            page_size: page.page_size,
            sort_key: page.sort_key,
            sort_direction: page.sort_direction,
            total_records: page.total_records,
            records: page
                .records
                .iter()
                .map(|r| BlocklistWithSeries {
                    item: blocklist_from_row(&r.blocklist),
                    series: series_from_row(&r.series),
                })
                .collect(),
        })
    }

    /// Every entry.
    pub async fn all(&self) -> ActivityResult<Vec<BlocklistItem>> {
        Ok(self
            .repo
            .all()
            .await?
            .iter()
            .map(blocklist_from_row)
            .collect())
    }

    /// Inserts an entry and returns its id.
    pub async fn insert(&self, item: &BlocklistItem) -> ActivityResult<i32> {
        let mut row = blocklist_to_row(item);
        row.id = 0;
        Ok(self.repo.insert(&row).await?)
    }

    /// `Block(remoteEpisode, message, source)`; a remote episode without a
    /// series is not blocklisted.
    pub async fn block(
        &self,
        remote: &RemoteEpisode,
        message: &str,
        source: Option<&str>,
    ) -> ActivityResult<()> {
        let Some(series) = remote.series.as_ref() else {
            return Ok(());
        };
        let release = &remote.release;
        let item = BlocklistItem {
            series_id: series.id,
            episode_ids: remote.episodes.iter().map(|e| e.id).collect(),
            source_title: release.title.clone(),
            quality: remote.parsed_episode_info.quality,
            date: Utc::now(),
            published_date: Some(release.publish_date),
            size: Some(release.size),
            indexer: Some(release.indexer.clone()),
            protocol: release.download_protocol,
            message: Some(message.to_string()),
            source: source.map(str::to_string),
            languages: remote.parsed_episode_info.languages.clone(),
            torrent_info_hash: if release.download_protocol == DownloadProtocol::Torrent {
                release.info_hash.clone()
            } else {
                None
            },
            ..Default::default()
        };
        self.insert(&item).await?;
        Ok(())
    }

    /// `Handle(DownloadFailedEvent)`.
    pub async fn record_failed(&self, event: &DownloadFailed) -> ActivityResult<()> {
        let data = &event.data;
        let torrent_info_hash = match &event.tracked {
            Some(t) if t.protocol == DownloadProtocol::Torrent => Some(t.download_id.clone()),
            _ => data_get(data, "torrentInfoHash").map(str::to_string),
        };
        let item = BlocklistItem {
            series_id: event.series_id,
            episode_ids: event.episode_ids.clone(),
            source_title: event.source_title.clone(),
            quality: event.quality,
            date: Utc::now(),
            published_date: data_get(data, "publishedDate").and_then(parse_date),
            size: Some(
                data_get(data, "size")
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0),
            ),
            indexer: data_get(data, "indexer").map(str::to_string),
            protocol: data_get(data, "protocol")
                .and_then(|p| p.parse().ok())
                .and_then(DownloadProtocol::from_i32)
                .unwrap_or_default(),
            message: Some(event.message.clone()),
            source: event.source.clone(),
            languages: event.languages.clone(),
            torrent_info_hash,
            indexer_flags: data_get(data, "indexerFlags")
                .map(parse_indexer_flags)
                .unwrap_or_default(),
            release_type: data_get(data, "releaseType")
                .and_then(parse_release_type)
                .unwrap_or_default(),
            id: 0,
        };
        self.insert(&item).await?;
        Ok(())
    }

    /// `Delete(id)`.
    pub async fn delete(&self, id: i32) -> ActivityResult<()> {
        self.repo.delete(id).await?;
        Ok(())
    }

    /// `Delete(ids)`.
    pub async fn delete_many(&self, ids: &[i32]) -> ActivityResult<()> {
        self.repo.delete_many(ids).await?;
        Ok(())
    }

    /// `ClearBlocklistCommand`.
    pub async fn clear(&self) -> ActivityResult<()> {
        self.repo.purge(false).await?;
        Ok(())
    }

    /// `HandleAsync(SeriesDeletedEvent)`.
    pub async fn delete_for_series(&self, series_ids: &[i32]) -> ActivityResult<()> {
        self.repo.delete_for_series(series_ids).await?;
        Ok(())
    }
}

fn parse_date(s: &str) -> Option<DateTime<Utc>> {
    let s = s.trim();
    if let Ok(d) = DateTime::parse_from_rfc3339(s) {
        return Some(d.with_timezone(&Utc));
    }
    chrono::NaiveDateTime::parse_from_str(s.trim_end_matches('Z'), "%Y-%m-%dT%H:%M:%S")
        .ok()
        .map(|d| d.and_utc())
}

/// `Enum.TryParse<IndexerFlags>` of `"Freeleech, Scene"` or a number.
pub fn parse_indexer_flags(s: &str) -> IndexerFlags {
    if let Ok(n) = s.trim().parse::<i32>() {
        return IndexerFlags(n);
    }
    let mut flags = IndexerFlags::NONE;
    for part in s.split(',') {
        let part = part.trim();
        if let Some((flag, _)) = IndexerFlags::NAMED
            .iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(part))
        {
            flags.insert(*flag);
        }
    }
    flags
}

/// `Enum.TryParse<ReleaseType>` (name, any case, or number).
pub fn parse_release_type(s: &str) -> Option<ReleaseType> {
    let s = s.trim();
    if let Ok(n) = s.parse::<i32>() {
        return ReleaseType::from_i32(n);
    }
    [
        ReleaseType::Unknown,
        ReleaseType::SingleEpisode,
        ReleaseType::MultiEpisode,
        ReleaseType::SeasonPack,
        ReleaseType::MultiSeasonPack,
    ]
    .into_iter()
    .find(|t| format!("{t:?}").eq_ignore_ascii_case(s))
}

#[async_trait]
impl BlocklistLookup for BlocklistService {
    async fn is_blocklisted(&self, series_id: SeriesId, release: &ReleaseInfo) -> PortResult<bool> {
        Ok(self
            .blocklisted(series_id, release)
            .await
            .map_err(Box::new)?)
    }
}

#[async_trait]
impl sonarr_download::TorrentBlocklist for BlocklistService {
    async fn is_blocklisted_torrent_hash(&self, series_id: i32, info_hash: &str) -> bool {
        match self
            .blocklisted_torrent_hash(SeriesId::new(series_id), info_hash)
            .await
        {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(error = %e, "blocklist lookup failed");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_flag_names() {
        assert_eq!(parse_indexer_flags("Freeleech, scene").bits(), 17);
        assert_eq!(parse_indexer_flags("").bits(), 0);
        assert_eq!(parse_indexer_flags("3").bits(), 3);
        assert_eq!(
            parse_release_type("seasonPack"),
            Some(ReleaseType::SeasonPack)
        );
    }
}
