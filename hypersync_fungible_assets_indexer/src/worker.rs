use std::time::Duration;

use anyhow::Context;
use chrono::{Duration as ChronoDuration, NaiveDateTime};
use hypersync_client::{
    Decoder,
    format::FixedSizeData,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;
use tokio::time::sleep;

use crate::{
    batch_db::{IncomingTransfer, TransferRow},
    db::{Db, TokenState},
    hypersync::RateLimitedHyperSyncClient,
};

const TRANSFER_TOPIC0_HEX: [u8; 32] = [
    0xdd, 0xf2, 0x52, 0xad, 0x1b, 0xe2, 0xc8, 0x9b, 0x69, 0xc2, 0xb0, 0x68, 0xfc, 0x37, 0x8d, 0xaa,
    0x95, 0x2b, 0xa7, 0xf1, 0x63, 0xc4, 0xa1, 0x16, 0x28, 0xf5, 0x5a, 0x4d, 0xf5, 0x23, 0xb3, 0xef,
];
const TRANSFER_EVENT_SIGNATURE: &str =
    "Transfer(address indexed from, address indexed to, uint256 value)";

pub struct TokenWorker {
    chain_id: i32,
    state: TokenState,
    db: Db,
    hypersync: RateLimitedHyperSyncClient,
    decoder: Decoder,
    transfer_topic0: FixedSizeData<32>,
    blocks_interval: u64,
    poll_interval: Duration,
    cooldown: ChronoDuration,
}

impl TokenWorker {
    pub fn new(
        chain_id: i32,
        state: TokenState,
        db: Db,
        hypersync: RateLimitedHyperSyncClient,
        blocks_interval: u64,
        poll_interval_seconds: u64,
        cooldown_seconds: i64,
    ) -> anyhow::Result<Self> {
        let decoder = Decoder::from_signatures(&[TRANSFER_EVENT_SIGNATURE])
            .context("Could not initialize Transfer event decoder")?;
        Ok(Self {
            chain_id,
            state,
            db,
            hypersync,
            decoder,
            transfer_topic0: TRANSFER_TOPIC0_HEX.into(),
            blocks_interval,
            poll_interval: Duration::from_secs(poll_interval_seconds),
            cooldown: ChronoDuration::seconds(cooldown_seconds),
        })
    }

    pub async fn run(mut self) -> anyhow::Result<()> {
        loop {
            if !self
                .db
                .token_has_relevant_campaign(self.chain_id, self.state.token, self.cooldown)
                .await?
            {
                tracing::info!(
                    chain_id = self.chain_id,
                    token = %self.state.token,
                    "pausing worker; no relevant campaigns"
                );
                self.db.mark_paused(self.chain_id, self.state.token).await?;
                return Ok(());
            }

            let windows = self
                .db
                .token_indexing_windows(self.chain_id, self.state.token)
                .await?;

            if self.state.last_indexed_block == 0 {
                self.seek_to_first_transfer().await?;
            }

            let from_block = (self.state.last_indexed_block + 1) as u64;
            let to_block_excl = from_block + self.blocks_interval;
            let addresses = vec![self.state.token];
            let query = Query::new()
                .from_block(from_block)
                .to_block_excl(to_block_excl)
                .where_logs(
                    LogFilter::all()
                        .and_address(&addresses)
                        .unwrap()
                        .and_topic0([self.transfer_topic0.clone()])
                        .unwrap(),
                )
                .select_log_fields([
                    LogField::BlockNumber,
                    LogField::TransactionHash,
                    LogField::Address,
                    LogField::LogIndex,
                    LogField::Topic0,
                    LogField::Topic1,
                    LogField::Topic2,
                    LogField::Topic3,
                    LogField::Data,
                ])
                .select_block_fields([BlockField::Timestamp]);

            let response = self.hypersync.get_events(query).await.with_context(|| {
                format!(
                    "HyperSync query failed for token {} on chain {} from block {from_block}",
                    self.state.token, self.chain_id
                )
            })?;

            let archive_tip = response.archive_height.unwrap_or(from_block);
            let next_block = response.next_block.max(from_block);

            let mut events: Vec<IncomingTransfer> = Vec::with_capacity(response.data.len());
            for data in response.data {
                let decoded = ProcessableEvent::new(&self.decoder, data)
                    .context("Could not decode Transfer event")?;
                let row = transfer_event_to_row(&decoded)?;
                let in_window = block_in_any_window(row.block_time, &windows);
                events.push(IncomingTransfer { row, in_window });
            }

            let mut batch = self.db.begin_batch(self.chain_id).await?;
            if !events.is_empty() {
                batch.apply_transfers(&events).await?;
            }
            let new_checkpoint = if next_block > 0 { (next_block - 1) as i64 } else { 0 };
            batch
                .set_last_indexed_block(self.state.token, new_checkpoint)
                .await?;
            batch.commit().await?;
            self.state.last_indexed_block = new_checkpoint;

            let events_in_window = events.iter().filter(|e| e.in_window).count();
            let latest_event_time = events.last().map(|e| e.row.block_time);
            let lag = archive_tip.saturating_sub(next_block);
            tracing::info!(
                chain_id = self.chain_id,
                token = %self.state.token,
                from_block,
                to_block = new_checkpoint,
                events_total = events.len(),
                events_in_window,
                latest_event_time = ?latest_event_time,
                archive_tip,
                lag,
                "indexed batch",
            );

            if next_block >= archive_tip {
                tracing::info!(
                    chain_id = self.chain_id,
                    token = %self.state.token,
                    last_indexed_block = self.state.last_indexed_block,
                    poll_interval_secs = self.poll_interval.as_secs(),
                    "caught up to archive tip, sleeping",
                );
                sleep(self.poll_interval).await;
            }
        }
    }

    async fn seek_to_first_transfer(&mut self) -> anyhow::Result<()> {
        let query = Query::new()
            .from_block(0)
            .where_logs(
                LogFilter::all()
                    .and_address(&[self.state.token])
                    .unwrap()
                    .and_topic0([self.transfer_topic0.clone()])
                    .unwrap(),
            )
            .select_log_fields([LogField::BlockNumber]);

        let response = self.hypersync.get_events(query).await.with_context(|| {
            format!(
                "Could not seek to first transfer for token {} on chain {}",
                self.state.token, self.chain_id
            )
        })?;

        let archive_tip = response.archive_height.unwrap_or(0);
        let checkpoint = match response.data.into_iter().next() {
            Some(first) => {
                let first_block: u64 = first
                    .log
                    .block_number
                    .context("First transfer event has no block number")?
                    .into();
                first_block.saturating_sub(1) as i64
            }
            None => archive_tip.saturating_sub(1) as i64,
        };

        if checkpoint <= self.state.last_indexed_block {
            return Ok(());
        }

        let mut batch = self.db.begin_batch(self.chain_id).await?;
        batch
            .set_last_indexed_block(self.state.token, checkpoint)
            .await?;
        batch.commit().await?;
        self.state.last_indexed_block = checkpoint;

        tracing::info!(
            chain_id = self.chain_id,
            token = %self.state.token,
            seeked_to_block = checkpoint,
            "seeked past empty history to the token's first transfer",
        );
        Ok(())
    }
}

fn block_in_any_window(t: NaiveDateTime, windows: &[(NaiveDateTime, NaiveDateTime)]) -> bool {
    windows.iter().any(|(from, to)| *from <= t && t <= *to)
}

fn transfer_event_to_row(event: &ProcessableEvent) -> anyhow::Result<TransferRow> {
    let from = event
        .get_indexed_address(0)
        .context("Could not decode Transfer.from")?;
    let to = event
        .get_indexed_address(1)
        .context("Could not decode Transfer.to")?;
    let value = event
        .get_data_uint(0)
        .context("Could not decode Transfer.value")?;
    Ok(TransferRow {
        token: event.address,
        block_number: event.block_number as i64,
        log_index: event.log_index as i32,
        block_time: event.timestamp,
        from,
        to,
        value,
    })
}

