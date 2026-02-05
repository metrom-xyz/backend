use anyhow::Context;
use metrom_aptos_indexer_sdk::{traits::ProcessableTransaction, utils::native_u64_to_wrapped_u64};
use metrom_commons::types::address::Address;

use crate::{batch_db::BatchDb, cache::Cache, entities::vault::Vault};

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_vault(
        &mut self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        id: Address,
        pool: Address,
        position_id: Address,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "INSERT INTO vaults(chain_id, id, pool_id, position_id)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &id, &pool, &position_id],
            )
            .await?;

        self.client
            .execute(
                "INSERT INTO vault_versions(
                    chain_id,
                    vault_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    position_id
                )
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &id,
                    &pool,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &pool,
                    &position_id,
                ],
            )
            .await?;

        cache.insert_vault(Vault::new(id, pool, position_id, true));

        Ok(())
    }

    pub async fn get_vault<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        id: Address,
        pool: Address,
    ) -> anyhow::Result<Option<&'a mut Vault>> {
        if !cache.contains_vault(id)
            && let Some(row) = self
                .client
                .query_opt(
                    "SELECT position_id
                    FROM vaults
                    WHERE chain_id = $1 AND id = $2 AND pool_id = $3",
                    &[&chain_id, &id, &pool],
                )
                .await?
        {
            cache.insert_vault(Vault::new(id, pool, row.try_get("position_id")?, false));
        }

        Ok(cache.get_vault_mut(id))
    }

    pub async fn get_vault_or_throw<'a>(
        &mut self,
        cache: &'a mut Cache,
        chain_id: i32,
        id: Address,
        pool: Address,
    ) -> anyhow::Result<&'a mut Vault> {
        self.get_vault(cache, chain_id, id, pool)
            .await
            .with_context(|| {
                format!("Could not get vault with id {id} in chain with id {chain_id}")
            })?
            .with_context(|| {
                format!("Pool with id {id} does not exist in chain with id {chain_id}")
            })
    }

    pub async fn persist_updated_vaults(
        &self,
        cache: &mut Cache,
        chain_id: i32,
        transaction: &ProcessableTransaction,
    ) -> anyhow::Result<()> {
        let updated_vaults = cache.updated_vaults();
        if updated_vaults.is_empty() {
            return Ok(());
        }

        #[derive(Default)]
        struct Params {
            ids: Vec<Address>,
            pool_ids: Vec<Address>,
            position_id: Vec<Address>,
        }

        let mut params = Params::default();
        for updated_vault in updated_vaults {
            params.ids.push(updated_vault.id());
            params.pool_ids.push(updated_vault.pool());
            params.position_id.push(updated_vault.position_id());
        }

        self.client
            .execute(
                "UPDATE vaults va
                SET position_id = v.position_id
                FROM UNNEST($1::BYTEA[], $2::BYTEA[], $3::BYTEA[])
                AS v(id, pool_id, position_id)
                WHERE va.chain_id = $3
                    AND va.id = v.id
                    AND va.pool_id = v.pool_id",
                &[
                    &params.ids,
                    &params.pool_ids,
                    &params.position_id,
                    &chain_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not batch update vaults in chain with id {} for block {}",
                    chain_id, transaction.block_number
                )
            })?;

        self.client
            .execute(
                "INSERT INTO vault_versions(
                    chain_id,
                    vault_id,
                    pool_id,
                    block_number,
                    \"timestamp\",
                    position_id
                )
                SELECT
                    $1,
                    v.vault_id,
                    v.pool_id,
                    $2,
                    $3,
                    v.position_id
                FROM UNNEST($4::BYTEA[], $5::BYTEA[], $6::BYTEA[])
                AS v(vault_id, pool_id, position_id)
                ON CONFLICT (chain_id, vault_id, pool_id, block_number)
                DO UPDATE SET
                    \"timestamp\" = EXCLUDED.\"timestamp\",
                    position_id = EXCLUDED.position_id",
                &[
                    &chain_id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &transaction.timestamp,
                    &params.ids,
                    &params.pool_ids,
                    &params.position_id,
                ],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not persist versioned vaults in chain with id {} at block {}",
                    chain_id, transaction.block_number
                )
            })?;

        Ok(())
    }
}
