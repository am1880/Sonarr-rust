//! Decision-engine tests, ported from upstream
//! `NzbDrone.Core.Test/DecisionEngineTests/**` (one module per fixture or
//! group of small fixtures). Upstream's NBuilder/Moq setup is replaced by
//! hand-built inputs and the small port mocks in `common`.

mod common;

mod acceptable_size;
mod maker;
mod prioritize;
mod rss_sync;
mod search;
mod simple_specs;
mod upgradable;
mod upgrade_specs;
