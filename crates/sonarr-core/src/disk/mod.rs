//! Disk and filesystem services, to be ported from upstream
//! `NzbDrone.Common/Disk` and `NzbDrone.Core/MediaFiles` helpers (free
//! space, transfers via move/copy/hardlink, recycle bin, permissions).
//! Blocking filesystem work goes through `tokio::fs` or `spawn_blocking`.
//!
//! Owner: the disk module.
