use anyhow::Context;
use chrono::{DateTime, Utc};
use metrom_commons::types::{
    amm_pool_id::AmmPoolId, chain_type::ChainType, specification::KpiGoal,
};
use metrom_resolver_client::{ByChainTypeAndId, ResolverClient};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::types::campaigns::MeasurableTarget;

pub struct MeasureParams {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
}

pub async fn measure(time: DateTime<Utc>, params: Arc<MeasureParams>) -> anyhow::Result<()> {
    let time = time.naive_utc();

    let measurable_campaigns = params
        .db
        .get_measurable_campaigns(params.chain_type, params.chain_id, time)
        .in_current_span()
        .await
        .context("Could not get measurable campaigns from the database")?;

    let mut measurable_tvl_pool_ids = HashSet::new();
    for measurable_campaign in measurable_campaigns.iter() {
        match measurable_campaign.kpi_specification.goal {
            KpiGoal::RangePoolTvl {
                lower_usd_target: _,
                upper_usd_target: _,
            } => match measurable_campaign.target {
                MeasurableTarget::AmmPoolTvl(pool_id) => measurable_tvl_pool_ids.insert(pool_id),
            },
        };
    }

    let mut selector: ByChainTypeAndId<HashSet<AmmPoolId>> = HashMap::new();
    selector
        .entry(params.chain_type)
        .or_default()
        .insert(params.chain_id, measurable_tvl_pool_ids.clone());

    let mut measurements = params
        .resolver
        .resolve_amm_pool_tvls(selector)
        .in_current_span()
        .await?
        .remove(&params.chain_type)
        .with_context(|| {
            format!(
                "Could not resolved AMM pool TVLs in chain with type {}",
                params.chain_type
            )
        })?
        .remove(&params.chain_id)
        .with_context(|| {
            format!(
                "Could not resolved AMM pool TVLs in chain with type {} and id {}",
                params.chain_type, params.chain_id
            )
        })?;

    let mut tvl_measurements = vec![];
    for id in measurable_tvl_pool_ids.into_iter() {
        if let Some(measurement) = measurements.remove(&id) {
            tvl_measurements.push((id, measurement));
        } else {
            tracing::warn!(
                "Could not measure TVL of pool with id {} in chain with id {}",
                id,
                params.chain_id
            );
        }
    }

    params
        .db
        .insert_amm_pool_tvl_measurements(
            params.chain_type,
            params.chain_id,
            time,
            tvl_measurements,
        )
        .in_current_span()
        .await
}
