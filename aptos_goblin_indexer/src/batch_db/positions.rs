use alloy::primitives::U256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_commons::types::address::Address;

use crate::{cache::Cache, entities::position::Position};

use super::BatchDb;

impl BatchDb {
    pub async fn get_or_create_position<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        vault: Address,
        pool: Address,
        owner: Address,
    ) -> anyhow::Result<&'a mut Position> {
        if !cache.contains_position(vault, owner) {
            let position = if let Some(row) = self
                .client
                .query_opt(
                    "SELECT shares
                    FROM positions
                    WHERE chain_id = $1 AND vault_id = $2 AND \"owner\" = $3",
                    &[&chain_id, &vault, &owner],
                )
                .await?
            {
                Position::new(vault, pool, owner, row.try_get("shares")?, false)
            } else {
                self.client
                    .execute(
                        "INSERT INTO positions(
                            chain_id,
                            vault_id,
                            pool_id,
                            \"owner\",
                            shares
                        ) VALUES ($1, $2, $3, $4, 0)",
                        &[&chain_id, &vault, &pool, &owner],
                    )
                    .await?;

                self.client
                    .execute(
                        "INSERT INTO position_versions(
                            chain_id,
                            vault_id,
                            pool_id,
                            \"owner\",
                            block_number,
                            \"timestamp\",
                            shares
                        ) VALUES ($1, $2, $3, $4, $5, $6, 0)
                        ON CONFLICT (chain_id, vault_id, pool_id, \"owner\", block_number)
                        DO NOTHING",
                        &[
                            &chain_id,
                            &vault,
                            &pool,
                            &owner,
                            &native_u64_to_wrapped_u64(transaction.block_number)?,
                            &transaction.timestamp,
                        ],
                    )
                    .await?;

                Position::new(vault, pool, owner, U256::ZERO, true)
            };

            cache.insert_position(position);
        }

        Ok(cache.get_position_mut(vault, owner).unwrap())
    }

    pub async fn get_position<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        vault: Address,
        pool: Address,
        owner: Address,
    ) -> anyhow::Result<Option<&'a mut Position>> {
        if !cache.contains_position(vault, owner)
            && let Some(row) = self
                .client
                .query_opt(
                    "SELECT shares
                    FROM positions
                    WHERE chain_id = $1
                        AND vault_id = $2
                        AND \"owner\" = $3",
                    &[&chain_id, &vault, &owner],
                )
                .await?
        {
            {
                cache.insert_position(Position::new(
                    vault,
                    pool,
                    owner,
                    row.try_get("shares")?,
                    false,
                ));
                assert!(
                    cache.contains_position(vault, owner),
                    "The just cached position is not in the cache as expected (contains check)"
                );
                assert!(
                    cache.get_position_mut(vault, owner).is_some(),
                    "The just cached position is not in the cache as expected (get check)"
                );
            }
        }

        Ok(cache.get_position_mut(vault, owner))
    }

    pub async fn persist_updated_positions(
        &self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        let positions: Vec<&Position> = cache.updated_positions();
        if positions.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            owners: Vec<Address>,
            vault_ids: Vec<Address>,
            pool_ids: Vec<Address>,
            shares: Vec<U256>,
        }

        let mut params = Params::default();
        for position in positions {
            params.vault_ids.push(position.vault_id());
            params.pool_ids.push(position.pool_id());
            params.owners.push(position.owner());
            params.shares.push(position.shares());
        }

        self.client
            .execute(
                "UPDATE positions p
                SET shares = v.shares
                FROM UNNEST($1::BYTEA[], $2::BYTEA[], $3::BYTEA[], $4::NUMERIC[])
                AS v(\"owner\", vault_id, pool_id, shares)
                WHERE p.chain_id = $5
                    AND p.\"owner\" = v.\"owner\"
                    AND p.vault_id = v.vault_id
                    AND p.pool_id = v.pool_id",
                &[
                    &params.owners,
                    &params.vault_ids,
                    &params.pool_ids,
                    &params.shares,
                    &chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update positions in chain with id {} for block {}",
                    chain_id, transaction.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO position_versions(
                    chain_id,
                    vault_id,
                    pool_id,
                    \"owner\",
                    block_number,
                    \"timestamp\",
                    shares
                )
                SELECT
                    $1,
                    v.vault_id,
                    v.pool_id,
                    v.\"owner\",
                    $2,
                    $3,
                    v.shares
                FROM UNNEST($4::BYTEA[], $5::BYTEA[], $6::BYTEA[], $7::NUMERIC[])
                AS v(vault_id, pool_id, \"owner\", shares)
                ON CONFLICT (chain_id, vault_id, pool_id, \"owner\", block_number)
                DO UPDATE
                SET shares = EXCLUDED.shares,
                    \"timestamp\" = EXCLUDED.\"timestamp\"",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &params.vault_ids,
                    &params.pool_ids,
                    &params.owners,
                    &params.shares,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned positions in chain with id {} at block {}",
                    chain_id, transaction.block_number
                )
            })?;

        Ok(())
    }
}
