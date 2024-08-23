use std::sync::Arc;

use metrom_commons::{clients::defillama::DefiLlamaClient, types::BigUint};
use thiserror::Error;

use crate::{commons::BaseTokens, db::Db, subgraph::AmmSubgraphClient};

use super::{
    update_token_prices_and_tvl_measurements::{
        update_token_prices_and_tvl_measurements, UpdateTokenPricesAndTvlMeasurementsError,
    },
    update_tokens_and_pools::{update_tokens_and_pools, UpdateTokensAndPoolsError},
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("An error occurred in the update tokens and pools task")]
    UpdateTokensAndPools(#[source] UpdateTokensAndPoolsError),
    #[error("An error occurred in the update TVL measurements task")]
    UpdateTvlMeasurements(#[source] UpdateTokenPricesAndTvlMeasurementsError),
}

#[derive(Clone)]
pub struct UpdateParams {
    pub chain_id: BigUint,
    pub db: Db,
    pub base_tokens: Arc<BaseTokens>,
    pub min_base_token_liquidity_usd: f64,
    pub max_measurements_range_seconds: i32,
    pub amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    pub defillama_client: DefiLlamaClient,
}

#[tracing::instrument(skip_all)]
pub async fn update(params: Arc<UpdateParams>) -> Result<(), UpdateError> {
    tracing::info!("Updating");

    let (block, pools) = update_tokens_and_pools(
        params.chain_id.clone(),
        params.db.clone(),
        params.amm_subgraph_clients.clone(),
        params.base_tokens.clone(),
    )
    .await
    .map_err(UpdateError::UpdateTokensAndPools)?;

    update_token_prices_and_tvl_measurements(
        params.chain_id.clone(),
        params.min_base_token_liquidity_usd,
        params.max_measurements_range_seconds,
        block,
        pools,
        params.db.clone(),
        params.base_tokens.clone(),
        params.defillama_client.clone(),
    )
    .await
    .map_err(UpdateError::UpdateTvlMeasurements)?;

    Ok(())
}
