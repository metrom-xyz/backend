use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{
    cache::Cache,
    entities::{alm_strategy::AlmStrategy, alm_strategy_position::AlmStrategyPosition},
    utils::native_u64_to_wrapped_u64,
};

use super::BatchDb;

impl BatchDb {
    pub async fn create_alm_strategy(
        &self,
        cache: &mut Cache,
        event: &ProcessableEvent,
        wrapper: Address,
        pool: Address,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "INSERT INTO alm_strategies(
                    chain_id,
                    wrapper_address,
                    pool_address,
                    liquidity
                )
                VALUES ($1, $2, $3, $4)
                ON CONFLICT DO NOTHING",
                &[&self.chain_id, &wrapper, &pool, &I256::ZERO],
            )
            .await?;

        self.client
            .execute(
                "INSERT INTO alm_strategy_versions(
                    chain_id,
                    wrapper_address,
                    block_number,
                    \"timestamp\",
                    liquidity
                ) VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[
                    &self.chain_id,
                    &wrapper,
                    &native_u64_to_wrapped_u64(event.block_number)?,
                    &event.timestamp,
                    &U256::ZERO,
                ],
            )
            .await?;

        cache.insert_alm_strategy(AlmStrategy::new(wrapper, pool, I256::ZERO, true));

        Ok(())
    }

    pub async fn get_alm_strategy_or_throw<'a>(
        &self,
        cache: &'a mut Cache,
        wrapper: Address,
    ) -> anyhow::Result<&'a mut AlmStrategy> {
        if !cache.contains_alm_strategy(wrapper) {
            let row = self
                .client
                .query_opt(
                    "SELECT pool_address, liquidity
                    FROM alm_strategies
                    WHERE chain_id = $1 AND wrapper_address = $2",
                    &[&self.chain_id, &wrapper],
                )
                .await?
                .with_context(|| {
                    format!(
                        "Could not find ALM strategy with wrapper {wrapper} in chain {}",
                        self.chain_id
                    )
                })?;

            cache.insert_alm_strategy(AlmStrategy::new(
                wrapper,
                row.try_get("pool_address")?,
                row.try_get("liquidity")?,
                false,
            ));
        }

        Ok(cache.get_alm_strategy_mut(wrapper).unwrap())
    }

    pub async fn get_or_create_alm_strategy_position<'a>(
        &self,
        cache: &'a mut Cache,
        event: &ProcessableEvent,
        wrapper: Address,
        owner: Address,
        pool: Address,
    ) -> anyhow::Result<&'a mut AlmStrategyPosition> {
        if !cache.contains_alm_strategy_position(wrapper, owner) {
            let row = self
                .client
                .query_opt(
                    "SELECT pool_address, liquidity
                    FROM alm_strategy_positions
                    WHERE chain_id = $1 AND wrapper_address = $2 AND \"owner\" = $3",
                    &[&self.chain_id, &wrapper, &owner],
                )
                .await?;

            let position = if let Some(row) = row {
                AlmStrategyPosition::new(
                    wrapper,
                    owner,
                    row.try_get("pool_address")?,
                    row.try_get("liquidity")?,
                    false,
                )
            } else {
                self.client
                    .execute(
                        "INSERT INTO alm_strategy_positions(
                            chain_id,
                            wrapper_address,
                            \"owner\",
                            pool_address,
                            liquidity
                        )
                        VALUES ($1, $2, $3, $4, $5)",
                        &[&self.chain_id, &wrapper, &owner, &pool, &I256::ZERO],
                    )
                    .await?;

                self.client
                    .execute(
                        "INSERT INTO alm_strategy_position_versions(
                            chain_id,
                            wrapper_address,
                            \"owner\",
                            block_number,
                            \"timestamp\",
                            pool_address,
                            liquidity
                        ) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                        &[
                            &self.chain_id,
                            &wrapper,
                            &owner,
                            &native_u64_to_wrapped_u64(event.block_number)?,
                            &event.timestamp,
                            &pool,
                            &U256::ZERO,
                        ],
                    )
                    .await?;

                AlmStrategyPosition::new(wrapper, owner, pool, I256::ZERO, true)
            };

            cache.insert_alm_strategy_position(position);
        }

        Ok(cache.get_alm_strategy_position_mut(wrapper, owner).unwrap())
    }

    pub async fn get_alm_strategy_position_or_throw<'a>(
        &self,
        cache: &'a mut Cache,
        wrapper: Address,
        owner: Address,
    ) -> anyhow::Result<&'a mut AlmStrategyPosition> {
        if !cache.contains_alm_strategy_position(wrapper, owner) {
            let row = self
                .client
                .query_opt(
                    "SELECT pool_address, liquidity
                    FROM alm_strategy_positions
                    WHERE chain_id = $1 AND wrapper_address = $2 AND \"owner\" = $3",
                    &[&self.chain_id, &wrapper, &owner],
                )
                .await?
                .with_context(|| {
                    format!(
                        "Could not find ALM strategy position for owner {owner} on wrapper {wrapper} in chain {}",
                        self.chain_id
                    )
                })?;

            cache.insert_alm_strategy_position(AlmStrategyPosition::new(
                wrapper,
                owner,
                row.try_get("pool_address")?,
                row.try_get("liquidity")?,
                false,
            ));
        }

        Ok(cache.get_alm_strategy_position_mut(wrapper, owner).unwrap())
    }

    pub async fn persist_updated_alm_strategies(
        &self,
        cache: &mut Cache,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let strategies = cache.updated_alm_strategies();
        if strategies.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            wrapper_addresses: Vec<Address>,
            liquidities: Vec<I256>,
        }

        let mut params = Params::default();
        for strategy in strategies {
            params.wrapper_addresses.push(strategy.wrapper_address());
            params.liquidities.push(strategy.liquidity());
        }

        self.client
            .execute(
                "UPDATE alm_strategies s
                SET liquidity = v.liquidity
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::NUMERIC[]
                ) AS v(
                    wrapper_address,
                    liquidity
                )
                WHERE s.chain_id = $3
                    AND s.wrapper_address = v.wrapper_address",
                &[
                    &params.wrapper_addresses,
                    &params.liquidities,
                    &self.chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update ALM strategies in chain with id {} for block {}",
                    self.chain_id, event.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO alm_strategy_versions(
                    chain_id,
                    wrapper_address,
                    block_number,
                    \"timestamp\",
                    liquidity
                )
                SELECT
                    $1,
                    v.wrapper_address,
                    $2,
                    $3,
                    v.liquidity
                FROM UNNEST(
                    $4::BYTEA[],
                    $5::NUMERIC[]
                ) AS v(
                    wrapper_address,
                    liquidity
                )
                ON CONFLICT (chain_id, wrapper_address, block_number)
                DO UPDATE
                SET
                    liquidity = EXCLUDED.liquidity,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &self.chain_id,
                    &native_u64_to_wrapped_u64(event.block_number)?,
                    &event.timestamp,
                    &params.wrapper_addresses,
                    &params.liquidities,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned ALM strategies in chain with id {} at block {}",
                    self.chain_id, event.block_number
                )
            })?;

        Ok(())
    }

    pub async fn persist_updated_alm_strategy_positions(
        &self,
        cache: &mut Cache,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let positions = cache.updated_alm_strategy_positions();
        if positions.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            wrapper_addresses: Vec<Address>,
            owners: Vec<Address>,
            pool_addresses: Vec<Address>,
            liquidities: Vec<I256>,
        }

        let mut params = Params::default();
        for position in positions {
            params.wrapper_addresses.push(position.wrapper_address());
            params.owners.push(position.owner());
            params.pool_addresses.push(position.pool());
            params.liquidities.push(position.liquidity());
        }

        self.client
            .execute(
                "UPDATE alm_strategy_positions p
                SET liquidity = v.liquidity
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::BYTEA[],
                    $3::NUMERIC[]
                ) AS v(
                    wrapper_address,
                    \"owner\",
                    liquidity
                )
                WHERE p.chain_id = $4
                    AND p.wrapper_address = v.wrapper_address
                    AND p.\"owner\" = v.\"owner\"",
                &[
                    &params.wrapper_addresses,
                    &params.owners,
                    &params.liquidities,
                    &self.chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update ALM strategy positions in chain with id {} for block {}",
                    self.chain_id, event.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO alm_strategy_position_versions(
                    chain_id,
                    wrapper_address,
                    \"owner\",
                    block_number,
                    \"timestamp\",
                    pool_address,
                    liquidity
                )
                SELECT
                    $1,
                    v.wrapper_address,
                    v.\"owner\",
                    $2,
                    $3,
                    v.pool_address,
                    v.liquidity
                FROM UNNEST(
                    $4::BYTEA[],
                    $5::BYTEA[],
                    $6::BYTEA[],
                    $7::NUMERIC[]
                ) AS v(
                    wrapper_address,
                    \"owner\",
                    pool_address,
                    liquidity
                )
                ON CONFLICT (chain_id, wrapper_address, \"owner\", block_number)
                DO UPDATE
                SET
                    pool_address = EXCLUDED.pool_address,
                    liquidity = EXCLUDED.liquidity,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &self.chain_id,
                    &native_u64_to_wrapped_u64(event.block_number)?,
                    &event.timestamp,
                    &params.wrapper_addresses,
                    &params.owners,
                    &params.pool_addresses,
                    &params.liquidities,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned ALM strategy positions in chain with id {} at block {}",
                    self.chain_id, event.block_number
                )
            })?;

        Ok(())
    }
}
