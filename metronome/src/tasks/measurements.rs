use chrono::{DateTime, Utc};
use metrom_commons::types::specification::KpiGoal;
use metrom_resolver_client::{ResolveError, ResolverClient};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use thiserror::Error;
use tracing::Instrument;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::{
    db::{ReadDbError, WriteDbError},
    types::campaigns::MeasurableTarget,
};

pub struct MeasureParams {
    pub chain_id: i32,
    pub db: Arc<Db>,
    pub resolver: Arc<ResolverClient>,
}

#[derive(Error, Debug)]
pub enum MeasureError {
    #[error("Could not get measurable campaigns")]
    GetMeasurableCampaigns(#[source] ReadDbError),
    #[error("Could not measure TVLs")]
    Resolve(#[source] ResolveError),
    #[error("No measurements in resolver response")]
    NoMeasurements,
    #[error("Could not store new measurements to the database")]
    SaveMeasurements(#[source] WriteDbError),
}

pub async fn measure(time: DateTime<Utc>, params: Arc<MeasureParams>) -> Result<(), MeasureError> {
    let time = time.naive_utc();

    let measurable_campaigns = params
        .db
        .get_measurable_campaigns(params.chain_id, time)
        .in_current_span()
        .await
        .map_err(MeasureError::GetMeasurableCampaigns)?;

    let mut measurable_tvl_pool_addresses = HashSet::new();
    for measurable_campaign in measurable_campaigns.iter() {
        match measurable_campaign.kpi_specification.goal {
            KpiGoal::RangePoolTvl {
                lower_usd_target: _,
                upper_usd_target: _,
            } => match measurable_campaign.target {
                MeasurableTarget::AmmPoolTvl(pool_address) => {
                    measurable_tvl_pool_addresses.insert(pool_address)
                }
            },
        };
    }

    let mut tvl_resolver_params = HashMap::new();
    tvl_resolver_params.insert(params.chain_id, measurable_tvl_pool_addresses.clone());

    let mut measurements = params
        .resolver
        .resolve_amm_pool_tvls(tvl_resolver_params)
        .in_current_span()
        .await
        .map_err(MeasureError::Resolve)?
        .remove(&params.chain_id)
        .ok_or(MeasureError::NoMeasurements)?;

    let mut tvl_measurements = vec![];
    for address in measurable_tvl_pool_addresses.into_iter() {
        if let Some(measurement) = measurements.remove(&address) {
            tvl_measurements.push((address, measurement));
        } else {
            tracing::warn!(
                "Could not measure TVL of pool with address {} in chain with id {}",
                address,
                params.chain_id
            );
        }
    }

    params
        .db
        .insert_amm_pool_tvl_measurements(params.chain_id, time, tvl_measurements)
        .in_current_span()
        .await
        .map_err(MeasureError::SaveMeasurements)
}
