//! Assembles the decision engine's [`DecisionSettings`] snapshot from the
//! config, delay profiles and release profiles.

use chrono::Utc;

use super::{ConfigService, DelayProfileService, ReleaseProfileService, SettingsResult};
use crate::app::AppContext;
use crate::decision::DecisionSettings;

/// The settings a decision run reads, as of now.
pub async fn decision_settings(ctx: &AppContext) -> SettingsResult<DecisionSettings> {
    Ok(DecisionSettings {
        config: ConfigService::new(ctx).decision_config().await?,
        delay_profiles: DelayProfileService::new(ctx).all().await?,
        release_profiles: ReleaseProfileService::new(ctx).all().await?,
        now: Utc::now(),
    })
}
