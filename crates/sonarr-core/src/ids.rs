//! Id newtypes for database entities. Each wraps the upstream `int` primary
//! key, serialises transparently as a number and converts to/from `i32`.

use std::fmt;

use serde::{Deserialize, Serialize};

macro_rules! define_id {
    ($( $(#[$meta:meta])* $name:ident ),+ $(,)?) => {
        $(
            $(#[$meta])*
            #[derive(
                Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default,
                Serialize, Deserialize,
            )]
            #[serde(transparent)]
            pub struct $name(pub i32);

            impl $name {
                /// Wraps a raw id.
                pub const fn new(id: i32) -> Self {
                    Self(id)
                }

                /// The raw id.
                pub const fn get(self) -> i32 {
                    self.0
                }
            }

            impl fmt::Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    fmt::Display::fmt(&self.0, f)
                }
            }

            impl From<i32> for $name {
                fn from(id: i32) -> Self {
                    Self(id)
                }
            }

            impl From<$name> for i32 {
                fn from(id: $name) -> i32 {
                    id.0
                }
            }
        )+
    };
}

define_id!(
    /// `Series.Id`.
    SeriesId,
    /// `Episodes.Id`.
    EpisodeId,
    /// `EpisodeFiles.Id`.
    EpisodeFileId,
    /// `QualityProfiles.Id`.
    QualityProfileId,
    /// `QualityDefinitions.Id`.
    QualityDefinitionId,
    /// `CustomFormats.Id`.
    CustomFormatId,
    /// `DelayProfiles.Id`.
    DelayProfileId,
    /// `ReleaseProfiles.Id`.
    ReleaseProfileId,
    /// `Indexers.Id`.
    IndexerId,
    /// `DownloadClients.Id`.
    DownloadClientId,
    /// `Notifications.Id`.
    NotificationId,
    /// `ImportLists.Id`.
    ImportListId,
    /// `Tags.Id`.
    TagId,
    /// `RootFolders.Id`.
    RootFolderId,
    /// `RemotePathMappings.Id`.
    RemotePathMappingId,
    /// `NamingConfig.Id`.
    NamingConfigId,
    /// `History.Id`.
    HistoryId,
    /// `Blocklist.Id`.
    BlocklistId,
    /// `SceneMappings.Id`.
    SceneMappingId,
    /// `Commands.Id`.
    CommandId,
    /// `AutoTagging.Id`.
    AutoTaggingId,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_serialise_transparently() {
        let id = SeriesId::new(42);
        assert_eq!(serde_json::to_string(&id).unwrap(), "42");
        assert_eq!(serde_json::from_str::<SeriesId>("7").unwrap(), SeriesId(7));
        assert_eq!(id.to_string(), "42");
        assert_eq!(i32::from(id), 42);
        assert_eq!(TagId::from(3).get(), 3);
    }
}
