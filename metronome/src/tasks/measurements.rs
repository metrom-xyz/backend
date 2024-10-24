use alloy::primitives::Address;
use chrono::{DateTime, Utc};
use metrom_resolver_client::{ResolveError, ResolverClient};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};
use thiserror::Error;

#[cfg_attr(test, mockall_double::double)]
use crate::db::Db;
use crate::db::{ReadDbError, WriteDbError};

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
        .get_measurable_tvl_campaigns(params.chain_id, time)
        .await
        .map_err(MeasureError::GetMeasurableCampaigns)?;

    let measurable_pool_addresses: HashSet<Address> = measurable_campaigns
        .iter()
        .map(|measurable_campaign| measurable_campaign.pool_address)
        .collect();

    let mut resolver_params = HashMap::new();
    resolver_params.insert(params.chain_id, measurable_pool_addresses.clone());

    let mut measurements = params
        .resolver
        .resolve_tvls(resolver_params)
        .await
        .map_err(MeasureError::Resolve)?
        .remove(&params.chain_id)
        .ok_or(MeasureError::NoMeasurements)?;

    let mut tvl_measurements = vec![];
    for address in measurable_pool_addresses.into_iter() {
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
        .insert_tvl_measurements(params.chain_id, time, tvl_measurements)
        .await
        .map_err(MeasureError::SaveMeasurements)
}
