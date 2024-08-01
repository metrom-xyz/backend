use std::sync::Arc;

use metrom_commons::{clients::defillama::DefiLlamaClient, types::BigUint};
use thiserror::Error;

use crate::{
    commons::BaseTokens,
    db::Db,
    subgraph::{AmmSubgraphClient, BlocksSubgraphClient, FetchLatestBlockError},
};

use super::{
    update_token_prices_and_tvl_measurements::{
        update_token_prices_and_tvl_measurements, UpdateTokenPricesAndTvlMeasurementsError,
    },
    update_tokens_and_pools::{update_tokens_and_pools, UpdateTokensAndPoolsError},
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("An error occurred while fetching the latest block with reorg offset applied, skipping update cycle")]
    FetchBlock(#[source] FetchLatestBlockError),
    #[error("An error occurred in the update tokens and pools task")]
    UpdateTokensAndPools(#[source] UpdateTokensAndPoolsError),
    #[error("An error occurred in the update TVL measurements task")]
    UpdateTvlMeasurements(#[source] UpdateTokenPricesAndTvlMeasurementsError),
}

#[derive(Clone)]
pub struct UpdateParams {
    pub db: Db,
    pub base_tokens: Arc<BaseTokens>,
    pub reorg_offset: BigUint,
    pub min_base_token_liquidity_usd: f64,
    pub max_measurements_duration_seconds: u64,
    pub blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    pub amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    pub defillama_client: DefiLlamaClient,
}

#[tracing::instrument(skip_all)]
pub async fn update(params: Arc<UpdateParams>) -> Result<(), UpdateError> {
    tracing::info!("Updating");

    let latest_valid_block = params
        .blocks_subgraph_client
        .fetch_latest_block(&params.reorg_offset)
        .await
        .map_err(UpdateError::FetchBlock)?;

    let pools = update_tokens_and_pools(
        &latest_valid_block.number,
        params.db.clone(),
        params.amm_subgraph_clients.clone(),
    )
    .await
    .map_err(UpdateError::UpdateTokensAndPools)?;

    update_token_prices_and_tvl_measurements(
        params.min_base_token_liquidity_usd,
        params.max_measurements_duration_seconds,
        latest_valid_block,
        pools,
        params.db.clone(),
        params.base_tokens.clone(),
        params.defillama_client.clone(),
    )
    .await
    .map_err(UpdateError::UpdateTvlMeasurements)?;

    Ok(())
}
