pub mod metrom;
mod official;

use std::collections::HashMap;

use alloy::primitives::U256;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm_pool_id::AmmPoolId, amm_pool_id_algorithm::AmmPoolIdAlgorithm,
    positions::ConcentratedAmmPoolLiquidityPositions,
};

use crate::{
    clients::gql::GqlClientError,
    gql::amms::algebra_integral::{
        metrom::{
            AlgebraIntegralMetromPriceableSubgraphClient, AlgebraIntegralMetromSubgraphClient,
        },
        official::{
            AlgebraIntegralOfficialPriceableSubgraphClient, AlgebraIntegralOfficialSubgraphClient,
        },
    },
    registry::SubgraphSchemaVariant,
    traits::{
        DataSource, Update,
        amm::{
            PriceableAmmDataSource, PriceableAmmPool, PriceableToken,
            concentrated_liquidity::{
                ConcentratedAmmPoolUpdateEvent, ConcentratedLiquidityAmmPool,
                ConcentratedLiquidityProcessableAmmDataSource,
            },
            ticks::{
                ActiveTick, ActiveTickAndLiquidityInRange, ConcentratedLiquidityPoolState, Tick,
                TicksAmmDataSource,
            },
        },
        tokenized_vault::TokenizedVaultDataSource,
    },
};

pub enum AlgebraIntegralSubgraphClient {
    Metrom(AlgebraIntegralMetromSubgraphClient),
    Official(AlgebraIntegralOfficialSubgraphClient),
}

impl AlgebraIntegralSubgraphClient {
    pub fn new(
        variant: SubgraphSchemaVariant,
        url: String,
        tokenized_vaults: Vec<Box<dyn TokenizedVaultDataSource>>,
    ) -> Result<Self, GqlClientError> {
        Ok(match variant {
            SubgraphSchemaVariant::Metrom => Self::Metrom(
                AlgebraIntegralMetromSubgraphClient::new(url, tokenized_vaults)?,
            ),
            SubgraphSchemaVariant::Official => {
                Self::Official(AlgebraIntegralOfficialSubgraphClient::new(url)?)
            }
        })
    }
}

#[async_trait::async_trait]
impl DataSource for AlgebraIntegralSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        match self {
            Self::Metrom(client) => client.ready(timestamp).await,
            Self::Official(client) => client.ready(timestamp).await,
        }
    }
}

#[async_trait::async_trait]
impl ConcentratedLiquidityProcessableAmmDataSource for AlgebraIntegralSubgraphClient {
    async fn fetch_concentrated_pool_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityAmmPool> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_concentrated_pool_at_block(block_number, pool_id)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_concentrated_pool_at_block(block_number, pool_id)
                    .await
            }
        }
    }

    async fn fetch_concentrated_positions_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedAmmPoolLiquidityPositions> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_concentrated_positions_at_block(block_number, pool_id)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_concentrated_positions_at_block(block_number, pool_id)
                    .await
            }
        }
    }

    fn supports_fetch_concentrated_updates_in_range(&self) -> bool {
        match self {
            Self::Metrom(client) => client.supports_fetch_concentrated_updates_in_range(),
            Self::Official(client) => client.supports_fetch_concentrated_updates_in_range(),
        }
    }

    async fn fetch_concentrated_updates_in_range(
        &self,
        pool_id: AmmPoolId,
        from: NaiveDateTime,
        to: NaiveDateTime,
    ) -> anyhow::Result<Vec<Update<ConcentratedAmmPoolUpdateEvent>>> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_concentrated_updates_in_range(pool_id, from, to)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_concentrated_updates_in_range(pool_id, from, to)
                    .await
            }
        }
    }
}

#[async_trait::async_trait]
impl TicksAmmDataSource for AlgebraIntegralSubgraphClient {
    async fn fetch_pool_state_at_block(
        &self,
        block_number: i64,
        pool_id: AmmPoolId,
    ) -> anyhow::Result<ConcentratedLiquidityPoolState> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_pool_state_at_block(block_number, pool_id)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_pool_state_at_block(block_number, pool_id)
                    .await
            }
        }
    }

    async fn fetch_pool_active_tick(&self, pool_id: AmmPoolId) -> anyhow::Result<ActiveTick> {
        match self {
            Self::Metrom(client) => client.fetch_pool_active_tick(pool_id).await,
            Self::Official(client) => client.fetch_pool_active_tick(pool_id).await,
        }
    }

    async fn fetch_pool_ticks_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<Vec<Tick>> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_pool_ticks_in_range(pool_id, lower_idx, upper_idx)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_pool_ticks_in_range(pool_id, lower_idx, upper_idx)
                    .await
            }
        }
    }

    async fn fetch_active_tick_and_liquidity_in_range(
        &self,
        pool_id: AmmPoolId,
        lower_idx: i32,
        upper_idx: i32,
    ) -> anyhow::Result<ActiveTickAndLiquidityInRange> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_active_tick_and_liquidity_in_range(pool_id, lower_idx, upper_idx)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_active_tick_and_liquidity_in_range(pool_id, lower_idx, upper_idx)
                    .await
            }
        }
    }
}

pub enum AlgebraIntegralPriceableSubgraphClient {
    Metrom(AlgebraIntegralMetromPriceableSubgraphClient),
    Official(AlgebraIntegralOfficialPriceableSubgraphClient),
}

impl AlgebraIntegralPriceableSubgraphClient {
    pub fn new(
        variant: SubgraphSchemaVariant,
        dex: String,
        url: String,
        supports_get_all_pools_with_tvl: bool,
        pool_id_algorithm: Option<AmmPoolIdAlgorithm>,
        fee_unit: Option<u32>,
    ) -> Result<Self, GqlClientError> {
        Ok(match variant {
            SubgraphSchemaVariant::Metrom => {
                Self::Metrom(AlgebraIntegralMetromPriceableSubgraphClient::new(
                    dex,
                    url,
                    supports_get_all_pools_with_tvl,
                    pool_id_algorithm,
                    fee_unit,
                )?)
            }
            SubgraphSchemaVariant::Official => {
                Self::Official(AlgebraIntegralOfficialPriceableSubgraphClient::new(
                    dex,
                    url,
                    supports_get_all_pools_with_tvl,
                    pool_id_algorithm,
                    fee_unit,
                )?)
            }
        })
    }
}

#[async_trait::async_trait]
impl DataSource for AlgebraIntegralPriceableSubgraphClient {
    async fn ready(&self, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
        match self {
            Self::Metrom(client) => client.ready(timestamp).await,
            Self::Official(client) => client.ready(timestamp).await,
        }
    }
}

#[async_trait::async_trait]
impl PriceableAmmDataSource for AlgebraIntegralPriceableSubgraphClient {
    fn supports_get_all_pools_with_tvl(&self) -> bool {
        match self {
            Self::Metrom(client) => client.supports_get_all_pools_with_tvl(),
            Self::Official(client) => client.supports_get_all_pools_with_tvl(),
        }
    }

    async fn fetch_priceable_pools_by_ids(
        &self,
        ids: Vec<AmmPoolId>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        match self {
            Self::Metrom(client) => client.fetch_priceable_pools_by_ids(ids).await,
            Self::Official(client) => client.fetch_priceable_pools_by_ids(ids).await,
        }
    }

    async fn fetch_priceable_pools_by_tokens(
        &self,
        base_token_addresses: Vec<Address>,
        quote_token_addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_priceable_pools_by_tokens(base_token_addresses, quote_token_addresses)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_priceable_pools_by_tokens(base_token_addresses, quote_token_addresses)
                    .await
            }
        }
    }

    async fn fetch_priceable_pools_containing_tokens(
        &self,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<AmmPoolId, PriceableAmmPool<PriceableToken>>> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_priceable_pools_containing_tokens(addresses)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_priceable_pools_containing_tokens(addresses)
                    .await
            }
        }
    }

    async fn fetch_active_liquidity_by_addresses(
        &self,
        pool_id: AmmPoolId,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, U256>> {
        match self {
            Self::Metrom(client) => {
                client
                    .fetch_active_liquidity_by_addresses(pool_id, addresses)
                    .await
            }
            Self::Official(client) => {
                client
                    .fetch_active_liquidity_by_addresses(pool_id, addresses)
                    .await
            }
        }
    }
}
