use alloy::primitives::I256;
use metrom_aptos_indexer_sdk::{
    types::ProcessableTransaction,
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_commons::types::address::Address;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn upsert_position(
        &self,
        chain_id: i32,
        transaction: &ProcessableTransaction,
        event_index: usize,
        token: Address,
        account: Address,
        unscaled_delta: I256,
    ) -> anyhow::Result<()> {
        let row = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_one(
                "SELECT token, v_token
                FROM reserves
                WHERE chain_id = $1 AND (a_token = $2 OR v_token = $2)",
                &[&chain_id, &token],
            )
            .in_current_span()
            .await?;

        let reserve_token: Address = row.try_get("token")?;
        let reserve_v_token: Address = row.try_get("v_token")?;

        let debt = token == reserve_v_token;

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO positions(
                    chain_id,
                    token,
                    debt,
                    account
                ) VALUES (
                    $1,
                    $2,
                    $3,
                    $4
                ) ON CONFLICT DO NOTHING",
                &[&chain_id, &reserve_token, &debt, &account],
            )
            .in_current_span()
            .await?;

        if unscaled_delta.is_zero() {
            return Ok(());
        }

        let last_balance = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_opt(
                "SELECT balance
                FROM position_versions
                WHERE chain_id = $1
                    AND token = $2
                    AND debt = $3
                    AND account = $4
                ORDER BY block_number DESC
                LIMIT 1",
                &[&chain_id, &reserve_token, &debt, &account],
            )
            .in_current_span()
            .await?;

        let unscaled_delta = if let Some(row) = last_balance {
            let balance: I256 = row.try_get("balance")?;
            balance + unscaled_delta
        } else {
            unscaled_delta
        };

        self.pool
            .get()
            .in_current_span()
            .await?
            .execute(
                "INSERT INTO position_versions(
                    chain_id,
                    token,
                    debt,
                    account,
                    block_number,
                    balance
                )
                VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT (
                    chain_id,
                    token,
                    debt,
                    account,
                    block_number
                )
                DO UPDATE
                SET balance = EXCLUDED.balance",
                &[
                    &chain_id,
                    &reserve_token,
                    &debt,
                    &account,
                    &native_u64_to_wrapped_u64(transaction.block_number)?,
                    &unscaled_delta,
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
                    token,
                    id,
                    debt,
                    account,
                    delta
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
                    &reserve_token,
                    &get_event_id(transaction, event_index),
                    &debt,
                    &account,
                    &unscaled_delta,
                ],
            )
            .in_current_span()
            .await?;

        Ok(())
    }
}
