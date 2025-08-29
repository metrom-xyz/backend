use alloy::primitives::I256;
use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    types::ProcessableTransaction,
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_commons::types::address::Address;
use tracing::Instrument;

use crate::utils::get_position_id;

use super::Db;

impl Db {
    pub async fn upsert_position(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        reserve_pool: Address,
        a_or_v_token: Address,
        account: Address,
        normalized_delta: I256,
    ) -> anyhow::Result<()> {
        let row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_one(
                "SELECT
                    token,
                    v_token
                FROM reserves
                WHERE chain_id = $1
                    AND \"pool\" = $2
                    AND (a_token = $3 OR v_token = $3)",
                &[&chain_id, &reserve_pool, &a_or_v_token],
            )
            .in_current_span()
            .await?;

        let reserve_token: Address = row.try_get("token")?;
        let reserve_v_token: Address = row.try_get("v_token")?;

        let debt = a_or_v_token == reserve_v_token;

        let id = get_position_id(a_or_v_token, debt, account);

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO positions(
                    chain_id,
                    id,
                    reserve_pool,
                    reserve_token,
                    debt,
                    account
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &id,
                    &reserve_pool,
                    &reserve_token,
                    &debt,
                    &account,
                ],
            )
            .in_current_span()
            .await?;

        if normalized_delta.is_zero() {
            return Ok(());
        }

        let maybe_row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_opt(
                "SELECT balance
                FROM position_versions
                WHERE chain_id = $1 AND position_id = $2
                ORDER BY block_number DESC
                LIMIT 1",
                &[&chain_id, &id],
            )
            .in_current_span()
            .await?;

        let normalized_new_balance = if let Some(row) = maybe_row {
            let balance: I256 = row.try_get("balance")?;
            balance + normalized_delta
        } else {
            normalized_delta
        };

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO position_versions(chain_id, position_id, block_number, balance)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_id, position_id, block_number)
                DO UPDATE
                SET balance = EXCLUDED.balance",
                &[
                    &chain_id,
                    &id,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &normalized_new_balance,
                ],
            )
            .in_current_span()
            .await?;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO liquidity_changes(
                    chain_id,
                    reserve_pool,
                    reserve_token,
                    position_id,
                    id,
                    \"timestamp\",
                    debt,
                    account,
                    delta
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4,
                    $5,
                    $6,
                    $7,
                    $8,
                    $9
                ) ON CONFLICT DO NOTHING",
                &[
                    &chain_id,
                    &reserve_pool,
                    &reserve_token,
                    &id,
                    &get_event_id(transaction, event_index),
                    &transaction.timestamp,
                    &debt,
                    &account,
                    &normalized_delta,
                ],
            )
            .in_current_span()
            .await?;

        let (normalized_supply_delta, normalized_debt_delta) = if debt {
            (I256::ZERO, normalized_delta)
        } else {
            (normalized_delta, I256::ZERO)
        };

        self.update_reserve(
            chain_id,
            transaction,
            event_index,
            reserve_pool,
            reserve_token,
            None,
            None,
            normalized_supply_delta,
            normalized_debt_delta,
        )
        .await
        .context("Could not update reserves")?;

        Ok(())
    }
}
