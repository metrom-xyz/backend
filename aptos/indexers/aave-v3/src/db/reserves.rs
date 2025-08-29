use std::sync::Arc;

use alloy::primitives::{I256, U256};
use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    types::ProcessableTransaction,
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::utils::RAY;

use super::Db;

impl Db {
    pub async fn insert_reserve(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        chain_adapter_client: Arc<ChainAdapterClient>,
        pool: Address,
        token: Address,
        a_token: Address,
        v_token: Address,
    ) -> anyhow::Result<()> {
        self.ensure_tokens_exist(
            chain_adapter_client,
            chain_id,
            vec![token, a_token, v_token],
        )
        .in_current_span()
        .await
        .context("Could not ensure reserve, a and v tokens existed in the database")?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO reserves(chain_id, \"pool\", token, a_token, v_token)
                VALUES ($1, $2, $3, $4, $5)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &pool, &token, &a_token, &v_token],
            )
            .in_current_span()
            .await?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO reserve_versions(
                    chain_id,
                    reserve_pool,
                    reserve_token,
                    block_number,
                    liquidity_index,
                    borrow_index,
                    supply,
                    debt
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    0,
                    0
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &pool,
                    &token,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &RAY,
                    &RAY,
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }

    pub async fn update_reserve(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        pool: Address,
        token: Address,
        liquidity_index: Option<U256>,
        borrow_index: Option<U256>,
        normalized_supply_delta: I256,
        normalized_debt_delta: I256,
    ) -> anyhow::Result<()> {
        let row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_opt(
                "SELECT
                    liquidity_index,
                    borrow_index,
                    supply,
                    debt
                FROM reserve_versions
                WHERE chain_id = $1 AND reserve_pool = $2 AND reserve_token = $3
                ORDER BY block_number DESC
                LIMIT 1",
                &[&chain_id, &pool, &token],
            )
            .in_current_span()
            .await?;

        struct Changes {
            balances: bool,
            indexes: bool,
            updated_liquidity_index: U256,
            updated_borrow_index: U256,
            updated_supply: I256,
            updated_debt: I256,
        }

        let changes = if let Some(row) = row {
            let last_liquidity_index: U256 = row.try_get("liquidity_index")?;
            let last_borrow_index: U256 = row.try_get("borrow_index")?;
            let last_supply: I256 = row.try_get("supply")?;
            let last_debt: I256 = row.try_get("debt")?;

            Changes {
                balances: !normalized_supply_delta.is_zero() || !normalized_supply_delta.is_zero(),
                indexes: liquidity_index.is_some_and(|index| last_liquidity_index != index)
                    || borrow_index.is_some_and(|index| last_borrow_index != index),
                updated_liquidity_index: liquidity_index.unwrap_or(last_liquidity_index),
                updated_borrow_index: borrow_index.unwrap_or(last_borrow_index),
                updated_supply: last_supply + normalized_supply_delta,
                updated_debt: last_debt + normalized_debt_delta,
            }
        } else {
            Changes {
                balances: true,
                indexes: true,
                updated_liquidity_index: liquidity_index
                    .context("No liquidity index provided for first version")?,
                updated_borrow_index: borrow_index
                    .context("No borrow index provided for first version")?,
                updated_supply: normalized_supply_delta,
                updated_debt: normalized_debt_delta,
            }
        };

        if changes.balances || changes.indexes {
            self.pool
                .get()
                .in_current_span()
                .await?
                .execute(
                    "INSERT INTO reserve_versions(
                        chain_id,
                        reserve_pool,
                        reserve_token,
                        block_number,
                        liquidity_index,
                        borrow_index,
                        supply,
                        debt
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4,
                        $5,
                        $6,
                        $7,
                        $8
                    )
                    ON CONFLICT (chain_id, reserve_pool, reserve_token, block_number)
                    DO UPDATE
                    SET
                        liquidity_index = EXCLUDED.liquidity_index,
                        borrow_index = EXCLUDED.borrow_index,
                        supply = EXCLUDED.supply,
                        debt = EXCLUDED.debt",
                    &[
                        &chain_id,
                        &pool,
                        &token,
                        &native_u64_to_wrapped_u64(transaction.block_number)?,
                        &changes.updated_liquidity_index,
                        &changes.updated_borrow_index,
                        &changes.updated_supply,
                        &changes.updated_debt,
                    ],
                )
                .in_current_span()
                .await?;
        }

        if changes.indexes {
            self.pool
                .get()
                .in_current_span()
                .await?
                .execute(
                    "INSERT INTO reserve_indexes_changes(
                        chain_id,
                        reserve_pool,
                        reserve_token,
                        id,
                        liquidity_index,
                        borrow_index
                    ) VALUES (
                        $1,
                        $2,
                        $3,
                        $4,
                        $5,
                        $6
                    )
                    ON CONFLICT (chain_id, id) DO NOTHING",
                    &[
                        &chain_id,
                        &pool,
                        &token,
                        &get_event_id(transaction, event_index),
                        &liquidity_index,
                        &borrow_index,
                    ],
                )
                .in_current_span()
                .await?;
        }

        Ok(())
    }
}
