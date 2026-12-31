use std::fmt;

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why an update had to give way to a full scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FullScanReason {
    NoIndex,
    NotJournaled,
    OutdatedSchema,
    NoRoot,
    NoCheckpoint,
    HistoryReset,
    NoHistory,
    HistoryLost,
    ReplayTimedOut,
    ReplayUnavailable,
    TooManyChanges,
    CorruptIndex,
}

impl fmt::Display for FullScanReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoIndex => "there is no index yet",
            Self::NotJournaled => "the drive keeps no change history",
            Self::OutdatedSchema => "the index was saved by an older version",
            Self::NoRoot => "the index is empty",
            Self::NoCheckpoint => "the index has no change-log position",
            Self::HistoryReset => "the volume's change history was reset",
            Self::NoHistory => "the volume has no change history",
            Self::HistoryLost => "the change log dropped events",
            Self::ReplayTimedOut => "the change log took too long to read",
            Self::ReplayUnavailable => "the change log couldn't be opened",
            Self::TooManyChanges => "too many folders changed",
            Self::CorruptIndex => "the saved index couldn't be read cleanly",
        })
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cancelled")]
    Cancelled,
    #[error("The index needs a full scan: {0}.")]
    NeedsFullScan(FullScanReason),
    /// The drive was ejected or unplugged; the last complete index stays.
    #[error("{0} was disconnected, so the scan stopped. The last complete index is kept.")]
    VolumeGone(String),
    /// Another Ballast process is writing this index.
    #[error("Another Ballast scan is updating the index. Try again when it has finished.")]
    Busy,
    #[error("Index: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error(transparent)]
    Io(#[from] std::io::Error),
    #[error("{0}")]
    Other(String),
}

impl Error {
    pub fn other(message: impl Into<String>) -> Self {
        Self::Other(message.into())
    }

    fn sqlite_code(&self) -> Option<rusqlite::ErrorCode> {
        match self {
            Self::Sqlite(rusqlite::Error::SqliteFailure(e, _)) => Some(e.code),
            _ => None,
        }
    }

    pub fn is_index_io_error(&self) -> bool {
        self.sqlite_code() == Some(rusqlite::ErrorCode::SystemIoFailure)
    }

    pub fn is_corruption(&self) -> bool {
        matches!(self.sqlite_code(), Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase))
    }
}
