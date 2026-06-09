use std::sync::Arc;

use alloy::primitives::U256;
use anyhow::Context;
use carbon_core::{
    datasource::BlockDetails,
    deserialize::ArrangeAccounts,
    error::{CarbonResult, Error},
    instruction::{DecodedInstruction, InstructionProcessorInputType},
    metrics::MetricsCollection,
    processor::Processor,
};
use carbon_orca_whirlpool_decoder::instructions::{
    WhirlpoolInstruction, open_position::OpenPosition,
    open_position_with_metadata::OpenPositionWithMetadata,
    open_position_with_token_extensions::OpenPositionWithTokenExtensions,
};
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use solana_pubkey::Pubkey;
use tokio_util::sync::CancellationToken;

use crate::db::{BatchDb, Db};

fn address(pubkey: &Pubkey) -> Address {
    Address::B256(pubkey.to_bytes().into())
}

fn tick_from_sqrt_price(sqrt_price: u128) -> i32 {
    let sqrt = sqrt_price as f64 / 2f64.powi(64);
    let price = sqrt * sqrt;
    (price.ln() / 1.0001f64.ln()).floor() as i32
}

pub struct OrcaInstructionProcessor {
    chain_id: i32,
    pool: Address,
    db: Arc<Db>,
    cancel: CancellationToken,
}

impl OrcaInstructionProcessor {
    pub fn new(chain_id: i32, pool: Address, db: Arc<Db>, cancel: CancellationToken) -> Self {
        Self {
            chain_id,
            pool,
            db,
            cancel,
        }
    }

    async fn process_inner(
        &self,
        input: InstructionProcessorInputType<WhirlpoolInstruction>,
    ) -> anyhow::Result<()> {
        let (metadata, instruction, _nested, _) = input;

        let slot = metadata.transaction_metadata.slot;
        let Some(timestamp) = metadata
            .transaction_metadata
            .block_time
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .map(|dt| dt.naive_utc())
        else {
            tracing::warn!("Skipping instruction at slot {slot}: block time is unknown");
            return Ok(());
        };

        let mut batch_db = self.db.begin_indexing().await?;

        let result = self.dispatch(&batch_db, slot, timestamp, instruction).await;

        match result {
            Ok(()) => batch_db.commit().await.context("Could not commit batch DB")?,
            Err(err) => {
                if let Err(rb_err) = batch_db.rollback().await {
                    tracing::error!("Could not rollback batch DB after error: {rb_err:?}");
                }
                return Err(err);
            }
        }

        Ok(())
    }

    async fn dispatch(
        &self,
        batch_db: &BatchDb,
        slot: u64,
        timestamp: NaiveDateTime,
        instruction: DecodedInstruction<WhirlpoolInstruction>,
    ) -> anyhow::Result<()> {
        let DecodedInstruction { data, accounts, .. } = instruction;
        match data {
            WhirlpoolInstruction::OpenPosition(open) => {
                if let Some(a) = OpenPosition::arrange_accounts(&accounts) {
                    self.open_position(
                        batch_db,
                        &a.whirlpool,
                        &a.position,
                        &a.position_mint,
                        &a.owner,
                        open.tick_lower_index,
                        open.tick_upper_index,
                    )
                    .await?;
                }
            }
            WhirlpoolInstruction::OpenPositionWithMetadata(open) => {
                if let Some(a) = OpenPositionWithMetadata::arrange_accounts(&accounts) {
                    self.open_position(
                        batch_db,
                        &a.whirlpool,
                        &a.position,
                        &a.position_mint,
                        &a.owner,
                        open.tick_lower_index,
                        open.tick_upper_index,
                    )
                    .await?;
                }
            }
            WhirlpoolInstruction::OpenPositionWithTokenExtensions(open) => {
                if let Some(a) = OpenPositionWithTokenExtensions::arrange_accounts(&accounts) {
                    self.open_position(
                        batch_db,
                        &a.whirlpool,
                        &a.position,
                        &a.position_mint,
                        &a.owner,
                        open.tick_lower_index,
                        open.tick_upper_index,
                    )
                    .await?;
                }
            }
            WhirlpoolInstruction::TradedEvent(event) => {
                batch_db
                    .update_pool_price(
                        self.chain_id,
                        slot,
                        timestamp,
                        address(&event.whirlpool),
                        tick_from_sqrt_price(event.post_sqrt_price),
                        U256::from(event.post_sqrt_price),
                    )
                    .await?;
            }
            WhirlpoolInstruction::LiquidityIncreasedEvent(event) => {
                self.apply_liquidity_change(
                    batch_db,
                    slot,
                    timestamp,
                    &event.whirlpool,
                    &event.position,
                    event.tick_lower_index,
                    event.tick_upper_index,
                    event.liquidity,
                    true,
                )
                .await?;
            }
            WhirlpoolInstruction::LiquidityDecreasedEvent(event) => {
                self.apply_liquidity_change(
                    batch_db,
                    slot,
                    timestamp,
                    &event.whirlpool,
                    &event.position,
                    event.tick_lower_index,
                    event.tick_upper_index,
                    event.liquidity,
                    false,
                )
                .await?;
            }
            _ => {}
        }

        batch_db
            .update_checkpointing(self.chain_id, self.pool, slot, timestamp)
            .await
            .with_context(|| format!("Could not update checkpoint with slot {slot}"))?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_liquidity_change(
        &self,
        batch_db: &BatchDb,
        slot: u64,
        timestamp: NaiveDateTime,
        whirlpool: &Pubkey,
        position: &Pubkey,
        tick_lower: i32,
        tick_upper: i32,
        liquidity: u128,
        increase: bool,
    ) -> anyhow::Result<()> {
        let pool_id = address(whirlpool);
        let position_id = address(position);

        batch_db
            .ensure_position(
                self.chain_id,
                pool_id,
                position_id,
                None,
                Address::ZERO_B256,
                tick_lower,
                tick_upper,
            )
            .await?;
        batch_db
            .change_position_liquidity(
                self.chain_id,
                slot,
                timestamp,
                pool_id,
                position_id,
                U256::from(liquidity),
                increase,
            )
            .await?;

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn open_position(
        &self,
        batch_db: &BatchDb,
        whirlpool: &Pubkey,
        position: &Pubkey,
        position_mint: &Pubkey,
        owner: &Pubkey,
        tick_lower: i32,
        tick_upper: i32,
    ) -> anyhow::Result<()> {
        batch_db
            .ensure_position(
                self.chain_id,
                address(whirlpool),
                address(position),
                Some(address(position_mint)),
                address(owner),
                tick_lower,
                tick_upper,
            )
            .await
    }
}

#[async_trait::async_trait]
impl Processor for OrcaInstructionProcessor {
    type InputType = InstructionProcessorInputType<WhirlpoolInstruction>;

    async fn process(
        &mut self,
        input: Self::InputType,
        _: Arc<MetricsCollection>,
    ) -> CarbonResult<()> {
        match self.process_inner(input).await {
            Ok(()) => Ok(()),
            Err(err) => {
                tracing::error!(
                    "Fatal error while processing instruction, cancelling pipeline: {err:?}"
                );
                self.cancel.cancel();
                Err(Error::Custom(err.to_string()))
            }
        }
    }
}

pub struct OrcaBlockDetailsProcessor {
    chain_id: i32,
    pool: Address,
    db: Arc<Db>,
    cancel: CancellationToken,
}

impl OrcaBlockDetailsProcessor {
    pub fn new(chain_id: i32, pool: Address, db: Arc<Db>, cancel: CancellationToken) -> Self {
        Self {
            chain_id,
            pool,
            db,
            cancel,
        }
    }
}

#[async_trait::async_trait]
impl Processor for OrcaBlockDetailsProcessor {
    type InputType = BlockDetails;

    async fn process(
        &mut self,
        input: Self::InputType,
        _: Arc<MetricsCollection>,
    ) -> CarbonResult<()> {
        if self.cancel.is_cancelled() {
            return Ok(());
        }
        let Some(timestamp) = input
            .block_time
            .and_then(|t| DateTime::from_timestamp(t, 0))
            .map(|dt| dt.naive_utc())
        else {
            return Ok(());
        };
        if let Err(err) = self
            .db
            .update_checkpointing(self.chain_id, self.pool, input.slot, timestamp)
            .await
        {
            tracing::error!("Fatal error while updating checkpoint, cancelling pipeline: {err:?}");
            self.cancel.cancel();
            return Err(Error::Custom(err.to_string()));
        }
        Ok(())
    }
}
