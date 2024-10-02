use std::sync::Arc;

use futures::stream::{FuturesUnordered, StreamExt};
use metrom_commons::{
    clients::{defillama::DefiLlamaClient, RetryableReqwestProvider},
    types::{BigUint, LightBlock},
};
use thiserror::Error;

use crate::{
    commons::BaseTokens,
    db::{Db, ReadDbError, WriteDbError},
    subgraph::{AmmSubgraphClient, FetchLatestIndexedBlockError},
};

use super::{
    update_token_prices_and_tvl_measurements::{
        update_token_prices_and_tvl_measurements, UpdateTokenPricesAndTvlMeasurementsError,
    },
    update_tokens_and_pools::{update_tokens_and_pools, UpdateTokensAndPoolsError},
};

#[derive(Error, Debug)]
pub enum UpdateError {
    #[error("Cannot fetch latest common indexed block from subgraphs")]
    FetchLatestCommonBlockAcrossAmms(#[source] FetchLatestCommonIndexedBlockAcrossAmmsError),
    #[error("Cannot get latest checkpoint")]
    GetCheckpoint(#[source] ReadDbError),
    #[error("An error occurred in the update tokens and pools task")]
    UpdateTokensAndPools(#[source] UpdateTokensAndPoolsError),
    #[error("An error occurred in the update TVL measurements task")]
    UpdateTvlMeasurements(#[source] UpdateTokenPricesAndTvlMeasurementsError),
    #[error("Could not advance checkpointing")]
    AdvanceCheckpointing(#[source] WriteDbError),
}

#[derive(Clone)]
pub struct UpdateParams {
    pub chain_id: BigUint,
    pub db: Db,
    pub rpc_provider: Arc<RetryableReqwestProvider>,
    pub base_tokens: Arc<BaseTokens>,
    pub min_base_token_liquidity_usd: f64,
    pub max_measurements_range_seconds: i32,
    pub amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    pub defillama_client: DefiLlamaClient,
}

#[tracing::instrument(skip_all)]
pub async fn update(params: Arc<UpdateParams>) -> Result<(), UpdateError> {
    if params.amm_subgraph_clients.is_empty() {
        tracing::info!("No AMM subgraph clients are available, returning");
        return Ok(());
    }

    let latest_common_block = fetch_latest_common_indexed_block_across_amms(
        params.amm_subgraph_clients.clone(),
        params.rpc_provider.clone(),
    )
    .await
    .map_err(UpdateError::FetchLatestCommonBlockAcrossAmms)?;

    let checkpoint = params
        .db
        .get_checkpoint(&params.chain_id)
        .await
        .map_err(UpdateError::GetCheckpoint)?;

    if checkpoint.is_some_and(|checkpoint| checkpoint.block_number >= latest_common_block.number) {
        tracing::info!("Skipping update cycle");
        return Ok(());
    }

    let pools = update_tokens_and_pools(
        params.chain_id.clone(),
        latest_common_block.clone(),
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
        latest_common_block.clone(),
        pools,
        params.db.clone(),
        params.base_tokens.clone(),
        params.defillama_client.clone(),
    )
    .await
    .map_err(UpdateError::UpdateTvlMeasurements)?;

    params
        .db
        .advance_checkpointing(&params.chain_id, &latest_common_block.number)
        .await
        .map_err(UpdateError::AdvanceCheckpointing)?;

    Ok(())
}

#[derive(Error, Debug)]
pub enum FetchLatestCommonIndexedBlockAcrossAmmsError {
    #[error("Cannot fetch latest indexed block from subgraph")]
    Fetch(#[source] FetchLatestIndexedBlockError),
    #[error("Could not fetch a common latest indexed block across subgraphs")]
    Nothing,
}

async fn fetch_latest_common_indexed_block_across_amms(
    amm_subgraph_clients: Arc<Vec<AmmSubgraphClient>>,
    rpc_provider: Arc<RetryableReqwestProvider          >,
) -> Result<LightBlock, FetchLatestCommonIndexedBlockAcrossAmmsError> {
    let mut futures = amm_subgraph_clients
        .iter()
        .map(|client| client.fetch_latest_indexed_block(rpc_provider.clone()))
        .collect::<FuturesUnordered<_>>();

    let mut latest_common_indexed_block: Option<LightBlock> = None;
    while let Some(res) = futures.next().await {
        let block = res.map_err(FetchLatestCommonIndexedBlockAcrossAmmsError::Fetch)?;

        if let Some(latest_common_indexed_block) = &mut latest_common_indexed_block {
            if block.number < latest_common_indexed_block.number {
                *latest_common_indexed_block = block;
            }
        } else {
            latest_common_indexed_block = Some(block)
        }
    }

    latest_common_indexed_block.ok_or(FetchLatestCommonIndexedBlockAcrossAmmsError::Nothing)
}
