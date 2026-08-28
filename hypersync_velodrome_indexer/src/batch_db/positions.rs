use alloy::primitives::{B256, I256, U256};
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{
    cache::Cache,
    entities::position::Position,
    utils::{native_u64_to_wrapped_u64, token_id_to_bytes},
};

use super::BatchDb;

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn get_or_create_position<'a>(
        &self,
        cache: &'a mut Cache,
        event: &ProcessableEvent,
        pool: Address,
        id: B256,
        lower_tick: i32,
        upper_tick: i32,
        nft_position_manager: Option<Address>,
    ) -> anyhow::Result<&'a mut Position> {
        let direct = nft_position_manager.is_none();
        let key = (nft_position_manager.unwrap_or(pool), id);

        if !cache.contains_position(key) {
            let db_id = if direct {
                &id.0
            } else {
                token_id_to_bytes(&id)
            };

            let row = self
                .client
                .query_opt(
                    "SELECT owner, liquidity, tokenized_vault_id
                    FROM positions
                    WHERE chain_id = $1
                        AND pool_address = $2
                        AND id = $3",
                    &[&self.chain_id, &pool, &db_id],
                )
                .await?;

            let position = if let Some(row) = row {
                Position::new(
                    id,
                    pool,
                    nft_position_manager,
                    row.try_get("owner")?,
                    row.try_get("liquidity")?,
                    row.try_get("tokenized_vault_id")?,
                    false,
                )
            } else {
                self.client
                    .execute(
                        "INSERT INTO positions(
                            chain_id,
                            pool_address,
                            id,
                            lower_tick,
                            upper_tick,
                            direct,
                            \"owner\",
                            liquidity,
                            nft_position_manager
                        )
                        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
                        &[
                            &self.chain_id,
                            &pool,
                            &db_id,
                            &lower_tick,
                            &upper_tick,
                            &direct,
                            &Address::ZERO_B160,
                            &I256::ZERO,
                            &nft_position_manager,
                        ],
                    )
                    .await?;

                self.client
                    .execute(
                        "INSERT INTO position_versions(
                            chain_id,
                            pool_address,
                            position_id,
                            block_number,
                            \"timestamp\",
                            owner,
                            liquidity
                        ) VALUES ($1, $2, $3, $4, $5, $6, $7)",
                        &[
                            &self.chain_id,
                            &pool,
                            &db_id,
                            &native_u64_to_wrapped_u64(event.block_number)?,
                            &event.timestamp,
                            &Address::ZERO_B160,
                            &U256::ZERO,
                        ],
                    )
                    .await?;

                Position::new(
                    id,
                    pool,
                    nft_position_manager,
                    Address::ZERO_B160,
                    I256::ZERO,
                    None,
                    true,
                )
            };

            cache.insert_position(position);
        }

        Ok(cache.get_position_mut(key).unwrap())
    }

    pub async fn get_nft_position<'a>(
        &self,
        cache: &'a mut Cache,
        nft_position_manager: Address,
        token_id: B256,
    ) -> anyhow::Result<Option<&'a mut Position>> {
        let key = (nft_position_manager, token_id);

        if !cache.contains_position(key) {
            let row = self
                .client
                .query_opt(
                    "SELECT
                        pool_address,
                        lower_tick,
                        upper_tick,
                        owner,
                        liquidity,
                        tokenized_vault_id
                    FROM positions
                    WHERE chain_id = $1
                        AND nft_position_manager = $2
                        AND id = $3",
                    &[
                        &self.chain_id,
                        &nft_position_manager,
                        &token_id_to_bytes(&token_id),
                    ],
                )
                .await?;

            let Some(row) = row else {
                return Ok(None);
            };

            cache.insert_position(Position::new(
                token_id,
                row.try_get("pool_address")?,
                Some(nft_position_manager),
                row.try_get("owner")?,
                row.try_get("liquidity")?,
                row.try_get("tokenized_vault_id")?,
                false,
            ));
        }

        Ok(Some(cache.get_position_mut(key).unwrap()))
    }

    pub async fn get_position_nft_position_manager(
        &self,
        pool: Address,
        token_id: B256,
    ) -> anyhow::Result<Option<Address>> {
        let row = self
            .client
            .query_opt(
                "SELECT nft_position_manager
                FROM positions
                WHERE chain_id = $1
                    AND pool_address = $2
                    AND id = $3",
                &[&self.chain_id, &pool, &token_id_to_bytes(&token_id)],
            )
            .await?;

        match row {
            Some(row) => Ok(row.try_get("nft_position_manager")?),
            None => Ok(None),
        }
    }

    pub async fn set_nft_position_tokenized_vault_id(
        &self,
        cache: &mut Cache,
        nft_position_manager: Address,
        token_id: B256,
        tokenized_vault_id: Option<Address>,
    ) -> anyhow::Result<()> {
        // A listed id that never materialized (its pool isn't indexed) is skipped,
        // not an error.
        if let Some(position) = self
            .get_nft_position(cache, nft_position_manager, token_id)
            .await
            .with_context(|| format!("Could not fetch NFT position with id {token_id}"))?
        {
            position.set_tokenized_vault_id(tokenized_vault_id);
        }

        Ok(())
    }

    pub async fn get_direct_position_or_throw<'a>(
        &self,
        cache: &'a mut Cache,
        pool: Address,
        id: B256,
    ) -> anyhow::Result<&'a mut Position> {
        let key = (pool, id);

        if !cache.contains_position(key) {
            // A pool-scoped Burn on an active pool must find its direct position:
            // the pool is indexed from creation, so a miss is a real gap, not JIT.
            let row = self
                .client
                .query_opt(
                    "SELECT pool_address, \"owner\", liquidity, tokenized_vault_id
                    FROM positions
                    WHERE chain_id = $1 AND pool_address = $2 AND id = $3",
                    &[&self.chain_id, &pool, &id],
                )
                .await?
                .with_context(|| {
                    format!(
                        "Could not find direct position with id {id} on pool {pool} in chain {}",
                        self.chain_id
                    )
                })?;

            cache.insert_position(Position::new(
                id,
                row.try_get("pool_address")?,
                None,
                row.try_get("owner")?,
                row.try_get("liquidity")?,
                row.try_get("tokenized_vault_id")?,
                false,
            ));
        }

        Ok(cache.get_position_mut(key).unwrap())
    }

    pub async fn persist_updated_positions(
        &self,
        cache: &mut Cache,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let positions: Vec<&Position> = cache.updated_positions();
        if positions.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params<'a> {
            ids: Vec<&'a [u8]>,
            pool_addresses: Vec<Address>,
            owners: Vec<Address>,
            liquidities: Vec<I256>,
            tokenized_vault_ids: Vec<Option<Address>>,
        }

        let mut params = Params::default();
        for position in positions {
            params.ids.push(position.db_id());
            params.pool_addresses.push(position.pool());
            params.owners.push(position.owner());
            params.liquidities.push(position.liquidity());
            params.tokenized_vault_ids.push(position.tokenized_vault_id());
        }

        self.client
            .execute(
                "UPDATE positions p
                SET
                    liquidity = v.liquidity,
                    \"owner\" = v.\"owner\",
                    tokenized_vault_id = v.tokenized_vault_id
                FROM UNNEST(
                    $1::BYTEA[],
                    $2::BYTEA[],
                    $3::NUMERIC[],
                    $4::BYTEA[],
                    $5::BYTEA[]
                )
                AS v(
                    id,
                    pool_address,
                    liquidity,
                    \"owner\",
                    tokenized_vault_id
                )
                WHERE p.chain_id = $6
                    AND p.id = v.id
                    AND p.pool_address = v.pool_address",
                &[
                    &params.ids,
                    &params.pool_addresses,
                    &params.liquidities,
                    &params.owners,
                    &params.tokenized_vault_ids,
                    &self.chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update positions in chain with id {} for block {}",
                    self.chain_id, event.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO position_versions(
                    chain_id,
                    pool_address,
                    position_id,
                    block_number,
                    \"timestamp\",
                    \"owner\",
                    liquidity
                )
                SELECT
                    $1,
                    v.pool_address,
                    v.position_id,
                    $2,
                    $3,
                    v.\"owner\",
                    v.liquidity
                FROM UNNEST(
                    $4::BYTEA[],
                    $5::BYTEA[],
                    $6::BYTEA[],
                    $7::NUMERIC[]
                ) AS v(
                    pool_address,
                    position_id,
                    \"owner\",
                    liquidity
                )
                ON CONFLICT (
                    chain_id,
                    pool_address,
                    position_id,
                    block_number
                )
                DO UPDATE
                SET
                    \"owner\" = EXCLUDED.\"owner\",
                    liquidity = EXCLUDED.liquidity,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &self.chain_id,
                    &native_u64_to_wrapped_u64(event.block_number)?,
                    &event.timestamp,
                    &params.pool_addresses,
                    &params.ids,
                    &params.owners,
                    &params.liquidities,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned positions in chain with id {} at block {}",
                    self.chain_id, event.block_number
                )
            })?;

        Ok(())
    }
}
