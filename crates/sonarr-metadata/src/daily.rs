//! Daily-series list from Sonarr services, ported from upstream
//! `DataAugmentation/DailySeries/DailySeriesDataProxy.cs`.

use async_trait::async_trait;
use serde::Deserialize;

use crate::cloud::{join_segments, CloudUrls};
use crate::error::Result;
use crate::http::default_client;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DailySeriesResource {
    tvdb_id: i32,
}

/// Upstream `IDailySeriesDataProxy`.
#[async_trait]
pub trait DailySeriesSource: Send + Sync {
    /// TVDB ids of series that air daily. Never fails: like upstream, any
    /// error is logged and an empty list returned.
    async fn get_daily_series_ids(&self) -> Vec<i32>;
}

/// Client for `GET {services}/dailyseries`.
#[derive(Debug, Clone)]
pub struct DailySeriesDataProxy {
    client: reqwest::Client,
    urls: CloudUrls,
}

impl DailySeriesDataProxy {
    /// Client against the default (production) URLs.
    pub fn new() -> Result<Self> {
        Ok(Self::with_client(default_client()?, CloudUrls::default()))
    }

    pub fn with_client(client: reqwest::Client, urls: CloudUrls) -> Self {
        Self { client, urls }
    }

    async fn fetch(&self) -> Result<Vec<i32>> {
        let url = join_segments(&self.urls.services, &["dailyseries"])?;
        let list = self
            .client
            .get(url)
            .send()
            .await?
            .error_for_status()?
            .json::<Vec<DailySeriesResource>>()
            .await?;
        Ok(list.into_iter().map(|d| d.tvdb_id).collect())
    }
}

#[async_trait]
impl DailySeriesSource for DailySeriesDataProxy {
    async fn get_daily_series_ids(&self) -> Vec<i32> {
        match self.fetch().await {
            Ok(ids) => ids,
            Err(e) => {
                tracing::warn!(error = %e, "Failed to get Daily Series");
                Vec::new()
            }
        }
    }
}
