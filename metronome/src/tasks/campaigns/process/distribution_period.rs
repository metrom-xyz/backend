use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::utils::{f64_to_scaled_u256, get_elapsed_seconds, GetElapsedSecondsError};
use thiserror::Error;

use crate::types::campaigns::ProcessableTargetedCampaign;

#[derive(Copy, Clone)]
pub struct DistributionPeriod {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub duration: f64,
    pub distributable_percentage: U256,
}

#[derive(Error, Debug)]
pub enum ProcessDistributionPeriodError {
    #[error("Could not get campaign duration in seconds")]
    GetCampaignDuration(#[source] GetElapsedSecondsError),
    #[error("Could not get campaign's last updated at value")]
    NoUpdatedAt,
    #[error("Could not determine the campaign's update period duration")]
    UpdatePeriodDuration(#[source] GetElapsedSecondsError),
}

pub fn process_distribution_period<G>(
    campaign: &ProcessableTargetedCampaign<G>,
    updating_to: NaiveDateTime,
) -> Result<DistributionPeriod, ProcessDistributionPeriodError> {
    let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)
        .map_err(ProcessDistributionPeriodError::GetCampaignDuration)?;

    let updating_from = campaign
        .updated_at
        .ok_or(ProcessDistributionPeriodError::NoUpdatedAt)?;
    let updating_to = updating_to.min(campaign.to);
    let update_period_duration = get_elapsed_seconds(updating_from, updating_to)
        .map_err(ProcessDistributionPeriodError::UpdatePeriodDuration)?;

    Ok(DistributionPeriod {
        from: updating_from,
        to: updating_to,
        duration: update_period_duration,
        distributable_percentage: f64_to_scaled_u256(update_period_duration / campaign_duration),
    })
}
