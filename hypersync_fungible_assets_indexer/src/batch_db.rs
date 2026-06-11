use std::collections::HashMap;

use alloy::primitives::{Address as AlloyAddress, I256, U256, address};
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Client;
use metrom_commons::types::address::Address;

const ZERO_ADDRESS_B160: AlloyAddress = address!("0000000000000000000000000000000000000000");
const DEAD_ADDRESS_B160: AlloyAddress = address!("000000000000000000000000000000000000dEaD");

fn is_blacklisted(addr: &Address) -> bool {
    match addr {
        Address::B160(a) => *a.0 == *ZERO_ADDRESS_B160 || *a.0 == *DEAD_ADDRESS_B160,
        Address::B256(_) | Address::B256Tagged { .. } => false,
    }
}

#[derive(Debug, Clone)]
pub struct TransferRow {
    pub token: Address,
    pub block_number: i64,
    pub log_index: i32,
    pub block_time: NaiveDateTime,
    pub from: Address,
    pub to: Address,
    pub value: U256,
}

#[derive(Debug, Clone)]
pub struct IncomingTransfer {
    pub row: TransferRow,
    pub in_window: bool,
}

pub struct BatchDb {
    chain_id: i32,
    client: Client,
}

impl BatchDb {
    pub async fn new(chain_id: i32, client: Client) -> anyhow::Result<Self> {
        client.execute("BEGIN", &[]).await?;
        Ok(Self { chain_id, client })
    }

    pub async fn apply_transfers(&mut self, events: &[IncomingTransfer]) -> anyhow::Result<()> {
        if events.is_empty() {
            return Ok(());
        }

        self.batch_insert_transfers(events).await?;

        let token = events[0].row.token;
        let max_block = events.iter().map(|e| e.row.block_number).max().unwrap();

        let mut deltas: HashMap<Address, I256> = HashMap::new();
        for e in events {
            let t = &e.row;
            debug_assert_eq!(t.token, token, "all transfers in a batch must share a token");
            let value_i256 = I256::try_from(t.value)
                .with_context(|| format!("Transfer value {} overflows I256", t.value))?;
            if !is_blacklisted(&t.from) {
                *deltas.entry(t.from).or_insert(I256::ZERO) -= value_i256;
            }
            if !is_blacklisted(&t.to) {
                *deltas.entry(t.to).or_insert(I256::ZERO) += value_i256;
            }
        }

        let mut positives_accounts: Vec<Address> = Vec::new();
        let mut positives_amounts: Vec<U256> = Vec::new();
        let mut negatives_accounts: Vec<Address> = Vec::new();
        let mut negatives_amounts: Vec<U256> = Vec::new();
        for (account, delta) in deltas {
            if delta.is_zero() {
                continue;
            }
            if delta.is_positive() {
                positives_accounts.push(account);
                positives_amounts.push(delta.unsigned_abs());
            } else {
                negatives_accounts.push(account);
                negatives_amounts.push(delta.unsigned_abs());
            }
        }

        if !positives_accounts.is_empty() {
            self.client
                .execute(
                    "INSERT INTO balances (chain_id, token, account, balance, last_updated_block)
                    SELECT $1, $2, account, amount, $3
                    FROM UNNEST($4::BYTEA[], $5::NUMERIC[]) AS t(account, amount)
                    ON CONFLICT (chain_id, token, account) DO UPDATE
                    SET balance = balances.balance + EXCLUDED.balance,
                        last_updated_block = EXCLUDED.last_updated_block",
                    &[
                        &self.chain_id,
                        &token,
                        &max_block,
                        &positives_accounts,
                        &positives_amounts,
                    ],
                )
                .await
                .context("Could not batch-apply positive balance deltas")?;
        }

        if !negatives_accounts.is_empty() {
            self.client
                .execute(
                    "UPDATE balances
                    SET balance = balance - t.amount,
                        last_updated_block = $3
                    FROM UNNEST($4::BYTEA[], $5::NUMERIC[]) AS t(account, amount)
                    WHERE balances.chain_id = $1
                      AND balances.token = $2
                      AND balances.account = t.account",
                    &[
                        &self.chain_id,
                        &token,
                        &max_block,
                        &negatives_accounts,
                        &negatives_amounts,
                    ],
                )
                .await
                .context("Could not batch-apply negative balance deltas")?;
        }

        Ok(())
    }

    async fn batch_insert_transfers(
        &mut self,
        events: &[IncomingTransfer],
    ) -> anyhow::Result<()> {
        let stored: Vec<&TransferRow> = events
            .iter()
            .filter_map(|e| if e.in_window { Some(&e.row) } else { None })
            .collect();
        if stored.is_empty() {
            return Ok(());
        }

        let tokens: Vec<Address> = stored.iter().map(|t| t.token).collect();
        let block_numbers: Vec<i64> = stored.iter().map(|t| t.block_number).collect();
        let log_indexes: Vec<i32> = stored.iter().map(|t| t.log_index).collect();
        let block_times: Vec<NaiveDateTime> = stored.iter().map(|t| t.block_time).collect();
        let froms: Vec<Address> = stored.iter().map(|t| t.from).collect();
        let tos: Vec<Address> = stored.iter().map(|t| t.to).collect();
        let values: Vec<U256> = stored.iter().map(|t| t.value).collect();

        self.client
            .execute(
                "INSERT INTO transfers(
                    chain_id, token, block_number, log_index, block_time,
                    from_address, to_address, value
                )
                SELECT $1, token, block_number, log_index, block_time,
                       from_address, to_address, value
                FROM UNNEST(
                    $2::BYTEA[],
                    $3::BIGINT[],
                    $4::INTEGER[],
                    $5::TIMESTAMP[],
                    $6::BYTEA[],
                    $7::BYTEA[],
                    $8::NUMERIC[]
                ) AS t(token, block_number, log_index, block_time,
                       from_address, to_address, value)
                ON CONFLICT DO NOTHING",
                &[
                    &self.chain_id,
                    &tokens,
                    &block_numbers,
                    &log_indexes,
                    &block_times,
                    &froms,
                    &tos,
                    &values,
                ],
            )
            .await
            .context("Could not batch-insert transfers")?;

        Ok(())
    }

    pub async fn set_last_indexed_block(
        &mut self,
        token: Address,
        block_number: i64,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "UPDATE indexing_checkpoints
                SET last_indexed_block = $3
                WHERE chain_id = $1 AND token = $2",
                &[&self.chain_id, &token, &block_number],
            )
            .await
            .with_context(|| {
                format!(
                    "Could not advance checkpoint for token {token} to block {block_number} on chain {}",
                    self.chain_id
                )
            })?;
        Ok(())
    }

    pub async fn commit(self) -> anyhow::Result<()> {
        self.client.execute("COMMIT", &[]).await?;
        Ok(())
    }
}
