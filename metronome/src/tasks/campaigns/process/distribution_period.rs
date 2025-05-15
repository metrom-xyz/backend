use alloy::primitives::U256;
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::utils::{f64_to_scaled_u256, get_elapsed_seconds};

use crate::types::campaigns::ProcessableTargetedCampaign;

#[derive(Debug, Copy, Clone)]
pub struct DistributionPeriod {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub duration: f64,
    pub distributable_percentage: U256,
}

pub fn process_distribution_period<G>(
    campaign: &ProcessableTargetedCampaign<G>,
    updating_to: NaiveDateTime,
) -> anyhow::Result<DistributionPeriod> {
    let campaign_duration = get_elapsed_seconds(campaign.from, campaign.to)?;

    let updating_from = campaign
        .updated_at
        .with_context(|| format!("No updated at in campaign with id {}", campaign.id))?;
    let updating_to = updating_to.min(campaign.to);
    let update_period_duration = get_elapsed_seconds(updating_from, updating_to)?;

    Ok(DistributionPeriod {
        from: updating_from,
        to: updating_to,
        duration: update_period_duration,
        distributable_percentage: f64_to_scaled_u256(update_period_duration / campaign_duration),
    })
}
