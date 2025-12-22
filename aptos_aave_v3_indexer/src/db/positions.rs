use alloy::primitives::{I256, U256};
use metrom_aptos_indexer_sdk::{
    types::ProcessableTransaction,
    utils::{get_event_id, native_u64_to_wrapped_u64},
};
use metrom_commons::types::address::Address;

use crate::{db::tokens::AaveTokenInfo, utils::get_position_id};

use super::Db;

impl Db {
    pub async fn ensure_position_created(
        &self,
        aave_token_info: &AaveTokenInfo,
        account: Address,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO positions(
                    chain_id,
                    id,
                    reserve_pool,
                    reserve_token,
                    debt,
                    account
                ) VALUES ($1, $2, $3, $4, $5, $6)
                ON CONFLICT DO NOTHING",
                &[
                    &aave_token_info.chain_id,
                    &get_position_id(aave_token_info.reserve_token, aave_token_info.debt, account),
                    &aave_token_info.reserve_pool,
                    &aave_token_info.reserve_token,
                    &aave_token_info.debt,
                    &account,
                ],
            )
            .await?;

        Ok(())
    }

    pub async fn apply_position_delta(
        &self,
        aave_token_info: &AaveTokenInfo,
        block_number: u64,
        account: Address,
        scaled_delta: I256,
    ) -> anyhow::Result<()> {
        let id = get_position_id(aave_token_info.reserve_token, aave_token_info.debt, account);

        let previous_balance = self
            .pool
            .get()
            .await?
            .query_opt(
                "SELECT balance
                FROM position_versions
                WHERE chain_id = $1 AND position_id = $2
                ORDER BY block_number DESC
                LIMIT 1",
                &[&aave_token_info.chain_id, &id],
            )
            .await?;

        let scaled_new_balance = if let Some(row) = previous_balance {
            let previous_scaled_balance: I256 = row.try_get("balance")?;
            previous_scaled_balance + scaled_delta
        } else {
            scaled_delta
        };

        if scaled_new_balance.is_negative() {
            anyhow::bail!(
                "Negative balance for position owned by {} after delta update",
                account
            );
        }

        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO position_versions(chain_id, position_id, block_number, balance)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_id, position_id, block_number)
                DO UPDATE
                SET balance = EXCLUDED.balance",
                &[
                    &aave_token_info.chain_id,
                    &id,
                    &native_u64_to_wrapped_u64(block_number)?,
                    &scaled_new_balance,
                ],
            )
            .await?;

        Ok(())
    }

    pub async fn create_liquidity_change_event(
        &self,
        aave_token_info: &AaveTokenInfo,
        transaction: &ProcessableTransaction,
        event_index: usize,
        account: Address,
        scaled_delta: I256,
    ) -> anyhow::Result<()> {
        let id = get_position_id(aave_token_info.reserve_token, aave_token_info.debt, account);

        self.pool
            .get()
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
                    &aave_token_info.chain_id,
                    &aave_token_info.reserve_pool,
                    &aave_token_info.reserve_token,
                    &id,
                    &get_event_id(transaction, event_index),
                    &transaction.timestamp,
                    &aave_token_info.debt,
                    &account,
                    &scaled_delta,
                ],
            )
            .await?;

        Ok(())
    }

    pub async fn create_liquidity_transfer_event(
        &self,
        aave_token_info: &AaveTokenInfo,
        transaction: &ProcessableTransaction,
        event_index: usize,
        from: Address,
        to: Address,
        scaled_amount: U256,
    ) -> anyhow::Result<()> {
        self.pool
            .get()
            .await?
            .execute(
                "INSERT INTO liquidity_transfers(
                    chain_id,
                    reserve_pool,
                    reserve_token,
                    id,
                    \"timestamp\",
                    debt,
                    from,
                    to,
                    amount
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
                    &aave_token_info.chain_id,
                    &aave_token_info.reserve_pool,
                    &aave_token_info.reserve_token,
                    &get_event_id(transaction, event_index),
                    &transaction.timestamp,
                    &aave_token_info.debt,
                    &from,
                    &to,
                    &scaled_amount,
                ],
            )
            .await?;

        Ok(())
    }
}
