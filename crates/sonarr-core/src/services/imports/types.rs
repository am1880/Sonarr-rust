//! Import decision and result types (upstream `ImportRejectionReason.cs`,
//! `ImportRejection.cs`, `ImportDecision.cs`, `ImportResult.cs`,
//! `ImportResultType.cs`).

use crate::models::{EpisodeFile, LocalEpisode};

macro_rules! rejection_reasons {
    ($($name:ident),+ $(,)?) => {
        /// Upstream `ImportRejectionReason` (names as upstream's enum).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
        pub enum ImportRejectionReason {
            #[default]
            $($name),+
        }

        impl ImportRejectionReason {
            /// The upstream enum member name.
            pub fn as_str(self) -> &'static str {
                match self {
                    $(Self::$name => stringify!($name)),+
                }
            }
        }
    };
}

rejection_reasons!(
    Unknown,
    FileLocked,
    UnknownSeries,
    DangerousFile,
    ExecutableFile,
    ArchiveFile,
    SeriesFolder,
    InvalidFilePath,
    UnsupportedExtension,
    PartialSeason,
    SeasonExtra,
    InvalidSeasonOrEpisode,
    UnableToParse,
    Error,
    DecisionError,
    NoEpisodes,
    MissingAbsoluteEpisodeNumber,
    EpisodeAlreadyImported,
    TitleMissing,
    TitleTba,
    MinimumFreeSpace,
    FullSeason,
    NoAudio,
    EpisodeUnexpected,
    EpisodeNotFoundInRelease,
    Sample,
    SampleIndeterminate,
    Unpacking,
    ExistingFileHasMoreEpisodes,
    SplitEpisode,
    UnverifiedSceneMapping,
    NotQualityUpgrade,
    NotRevisionUpgrade,
    NotCustomFormatUpgrade,
);

impl std::fmt::Display for ImportRejectionReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Upstream `RejectionType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RejectionType {
    #[default]
    Permanent,
    Temporary,
}

/// Upstream `ImportRejection`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportRejection {
    pub reason: ImportRejectionReason,
    pub message: String,
    pub kind: RejectionType,
}

impl ImportRejection {
    /// A permanent rejection.
    pub fn new(reason: ImportRejectionReason, message: impl Into<String>) -> Self {
        Self {
            reason,
            message: message.into(),
            kind: RejectionType::Permanent,
        }
    }
}

impl std::fmt::Display for ImportRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.kind_str(), self.message)
    }
}

impl ImportRejection {
    fn kind_str(&self) -> &'static str {
        match self.kind {
            RejectionType::Permanent => "Permanent",
            RejectionType::Temporary => "Temporary",
        }
    }
}

/// Upstream `ImportDecision`. `local_episode` is `None` for results that
/// are not about a file (e.g. "Import path is mapped to a series folder").
#[derive(Debug, Clone, PartialEq)]
pub struct ImportDecision {
    pub local_episode: Option<LocalEpisode>,
    pub rejections: Vec<ImportRejection>,
}

impl ImportDecision {
    pub fn new(local_episode: LocalEpisode, rejections: Vec<ImportRejection>) -> Self {
        Self {
            local_episode: Some(local_episode),
            rejections,
        }
    }

    /// A decision with a single rejection.
    pub fn rejected(local_episode: Option<LocalEpisode>, rejection: ImportRejection) -> Self {
        Self {
            local_episode,
            rejections: vec![rejection],
        }
    }

    /// Upstream `Approved`: no rejections.
    pub fn approved(&self) -> bool {
        self.rejections.is_empty()
    }
}

/// Upstream `ImportResultType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportResultType {
    Imported,
    Rejected,
    Skipped,
}

/// Upstream `ImportResult`.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportResult {
    pub decision: ImportDecision,
    pub episode_file: Option<EpisodeFile>,
    pub errors: Vec<String>,
}

impl ImportResult {
    /// A result with errors (skipped when the decision was approved,
    /// rejected otherwise).
    pub fn with_errors(decision: ImportDecision, errors: Vec<String>) -> Self {
        Self {
            decision,
            episode_file: None,
            errors,
        }
    }

    /// A result with one error message.
    pub fn error(decision: ImportDecision, error: impl Into<String>) -> Self {
        Self::with_errors(decision, vec![error.into()])
    }

    /// An imported file.
    pub fn imported(decision: ImportDecision, episode_file: EpisodeFile) -> Self {
        Self {
            decision,
            episode_file: Some(episode_file),
            errors: Vec::new(),
        }
    }

    /// Upstream `Result`.
    pub fn result(&self) -> ImportResultType {
        if self.errors.is_empty() {
            ImportResultType::Imported
        } else if self.decision.approved() {
            ImportResultType::Skipped
        } else {
            ImportResultType::Rejected
        }
    }

    /// The file this result is about, if any.
    pub fn local_episode(&self) -> Option<&LocalEpisode> {
        self.decision.local_episode.as_ref()
    }
}
