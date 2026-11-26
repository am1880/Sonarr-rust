//! Metadata links appended to messages (upstream `MetadataLinkType`,
//! `NotificationMetadataLink` and `NotificationMetadataLinkGenerator`).

use crate::SeriesInfo;

/// Upstream `MetadataLinkType` (stored as integers in settings).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MetadataLinkType {
    Imdb = 0,
    Tvdb = 1,
    Tvmaze = 2,
    Trakt = 3,
}

impl MetadataLinkType {
    pub fn from_i32(value: i32) -> Option<Self> {
        Some(match value {
            0 => Self::Imdb,
            1 => Self::Tvdb,
            2 => Self::Tvmaze,
            3 => Self::Trakt,
            _ => return None,
        })
    }

    /// The `[FieldOption(Label)]`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Imdb => "IMDb",
            Self::Tvdb => "TVDb",
            Self::Tvmaze => "TVMaze",
            Self::Trakt => "Trakt",
        }
    }

    /// All values in declaration order.
    pub const ALL: [MetadataLinkType; 4] = [Self::Imdb, Self::Tvdb, Self::Tvmaze, Self::Trakt];
}

/// A link to a metadata site (upstream `NotificationMetadataLink`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetadataLink {
    pub kind: Option<MetadataLinkType>,
    pub label: String,
    pub link: String,
}

/// The link of type `kind` for `series`, when the series has the id it
/// needs.
pub fn metadata_link(kind: MetadataLinkType, series: &SeriesInfo) -> Option<MetadataLink> {
    let link = match kind {
        MetadataLinkType::Imdb => {
            let imdb = series.imdb_id.as_deref().filter(|i| !i.trim().is_empty())?;
            format!("https://www.imdb.com/title/{imdb}")
        }
        MetadataLinkType::Tvdb if series.tvdb_id > 0 => {
            format!("http://www.thetvdb.com/?tab=series&id={}", series.tvdb_id)
        }
        MetadataLinkType::Trakt if series.tvdb_id > 0 => format!(
            "http://trakt.tv/search/tvdb/{}?id_type=show",
            series.tvdb_id
        ),
        MetadataLinkType::Tvmaze if series.tv_maze_id > 0 => {
            format!("http://www.tvmaze.com/shows/{}/_", series.tv_maze_id)
        }
        _ => return None,
    };
    Some(MetadataLink {
        kind: Some(kind),
        label: kind.label().to_string(),
        link,
    })
}

/// Upstream `NotificationMetadataLinkGenerator.GenerateLinks`: the links
/// for the selected `metadata_links` (stored integers), skipping unknown
/// values and links the series has no id for.
pub fn generate_links(series: Option<&SeriesInfo>, metadata_links: &[i32]) -> Vec<MetadataLink> {
    let Some(series) = series else {
        return Vec::new();
    };
    metadata_links
        .iter()
        .filter_map(|l| MetadataLinkType::from_i32(*l))
        .filter_map(|kind| metadata_link(kind, series))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_need_ids() {
        let series = SeriesInfo {
            tvdb_id: 5,
            imdb_id: Some("tt1".into()),
            ..Default::default()
        };
        let links = generate_links(Some(&series), &[0, 1, 2, 3, 9]);
        let labels: Vec<_> = links.iter().map(|l| l.label.as_str()).collect();
        assert_eq!(labels, ["IMDb", "TVDb", "Trakt"]);
        assert_eq!(links[2].link, "http://trakt.tv/search/tvdb/5?id_type=show");
        assert!(generate_links(None, &[0]).is_empty());
    }
}
