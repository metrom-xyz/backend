use std::time::Duration;

use alloy::primitives::{B256, keccak256};
use anyhow::Context;
use chrono::Duration as ChronoDuration;
use hypersync_client::{
    Decoder,
    format::FixedSizeData,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::{
    HyperSyncIndexerBatchDb, HyperSyncProcessor, ProcessableEvent,
};
use tokio::time::sleep;

use crate::{
    db::{Db, PoolState},
    hypersync::RateLimitedHyperSyncClient,
    processor::{
        EventsProcessor, rebalance::decode_rebalance, strategy_created::decode_strategy_created,
    },
    types::ChainConfig,
};

const EVENT_SIGNATURES: [&str; 11] = [
    "PoolCreated(address indexed,address indexed,int24 indexed,address)",
    "IncreaseLiquidity(uint256 indexed,uint128,uint256,uint256)",
    "DecreaseLiquidity(uint256 indexed,uint128,uint256,uint256)",
    "Transfer(address indexed,address indexed,uint256 indexed)",
    "Initialize(uint160,int24)",
    "Swap(address indexed,address indexed,int256,int256,uint160,uint128,int24)",
    "Mint(address,address indexed,int24 indexed,int24 indexed,uint128,uint256,uint256)",
    "Burn(address indexed,int24 indexed,int24 indexed,uint128,uint256,uint256)",
    // ALM LP-wrapper ERC20 share Transfer: same topic0 as the NFPM tokenId
    // Transfer above but only two indexed topics, so the decoder keys it apart.
    "Transfer(address indexed,address indexed,uint256)",
    "StrategyCreated((address,(address,address,uint24,int24,int24,uint128)[],(uint8,int24,int24,int24,uint256),address,address))",
    // AlmCore singleton Rebalance: burns ammPositionIdBefore, mints
    // ammPositionIdAfter; the after-position inherits the before's strategy link.
    "Rebalance((address,(address,address,uint24,int24,int24,uint128),uint160,uint256,uint256,uint256,uint256))",
];

fn topic0_of(signature: &str) -> B256 {
    keccak256(signature.replace("indexed", "").replace(" ", ""))
}

pub struct PoolWorker {
    chain_id: i32,
    state: PoolState,
    db: Db,
    hypersync: RateLimitedHyperSyncClient,
    processor: EventsProcessor,
    decoder: Decoder,
    topic0s: Vec<FixedSizeData<32>>,
    pool_created_topic0: FixedSizeData<32>,
    transfer_topic0: FixedSizeData<32>,
    pool_created_selector: B256,
    strategy_created_selector: B256,
    rebalance_selector: B256,
    factory_addresses: Vec<Address>,
    base_filter_addresses: Vec<Address>,
    start_block: u64,
    blocks_interval: u64,
    poll_interval: Duration,
    cooldown: ChronoDuration,
}

impl PoolWorker {
    pub fn new(
        chain_id: i32,
        state: PoolState,
        db: Db,
        hypersync: RateLimitedHyperSyncClient,
        processor: EventsProcessor,
        cfg: &ChainConfig,
    ) -> anyhow::Result<Self> {
        let decoder = Decoder::from_signatures(&EVENT_SIGNATURES)
            .context("Could not initialize Velodrome events decoder")?;
        let topic0s: Vec<FixedSizeData<32>> = EVENT_SIGNATURES
            .iter()
            .map(|signature| topic0_of(signature).0.into())
            .collect();

        let pool_created_selector = topic0_of(EVENT_SIGNATURES[0]);
        let pool_created_topic0: FixedSizeData<32> = pool_created_selector.0.into();
        let transfer_topic0: FixedSizeData<32> = topic0_of(EVENT_SIGNATURES[3]).0.into();
        let strategy_created_selector = topic0_of(EVENT_SIGNATURES[9]);
        let rebalance_selector = topic0_of(EVENT_SIGNATURES[10]);

        // The static part of the filter: the pool itself; every NFPM (shared
        // contracts carrying IncreaseLiquidity/Transfer matched per-tx against
        // pool Mints, one per CL factory deployment); every CL factory (this
        // pool's PoolCreated bootstrap); the ALM factory (StrategyCreated); and
        // the ALM core singleton (Rebalance). This pool's LP-wrappers are added
        // per-loop from the alm_strategies table, so wrappers discovered mid-run
        // are picked up on the next batch — no static wrapper list needed.
        let mut base_filter_addresses = vec![
            state.pool_address,
            cfg.alm_factory_address,
            cfg.alm_core_address,
        ];
        base_filter_addresses.extend(cfg.nft_position_manager_addresses.iter().copied());
        base_filter_addresses.extend(cfg.factory_addresses.iter().copied());

        Ok(Self {
            chain_id,
            state,
            db,
            hypersync,
            processor,
            decoder,
            topic0s,
            pool_created_topic0,
            transfer_topic0,
            pool_created_selector,
            strategy_created_selector,
            rebalance_selector,
            factory_addresses: cfg.factory_addresses.clone(),
            base_filter_addresses,
            start_block: cfg.start_block,
            blocks_interval: cfg.blocks_interval,
            poll_interval: Duration::from_secs(cfg.poll_interval_seconds),
            cooldown: ChronoDuration::seconds(cfg.campaign_cooldown_seconds),
        })
    }

    pub async fn run(mut self) -> anyhow::Result<()> {
        loop {
            if !self
                .db
                .pool_has_relevant_campaign(self.chain_id, self.state.pool_address, self.cooldown)
                .await?
            {
                tracing::info!(
                    "Pausing worker for pool {} on chain {}; no relevant campaigns",
                    self.state.pool_address,
                    self.chain_id
                );
                self.db
                    .mark_paused(self.chain_id, self.state.pool_address)
                    .await?;
                return Ok(());
            }

            if self.state.last_indexed_block == 0 {
                self.seek_to_pool_creation().await?;
            }

            // Rebuild the filter each batch so LP-wrappers discovered from this
            // pool's StrategyCreated events (persisted to alm_strategies) are
            // picked up on the next batch — a wrapper created at block X is added
            // going forward, catching its share Transfers from its creation.
            let mut filter_addresses = self.base_filter_addresses.clone();
            filter_addresses.extend(
                self.db
                    .get_alm_wrapper_addresses_for_pool(self.chain_id, self.state.pool_address)
                    .await?,
            );

            let from_block = (self.state.last_indexed_block + 1) as u64;
            let to_block_excl = from_block + self.blocks_interval;
            let query = Query::new()
                .from_block(from_block)
                .to_block_excl(to_block_excl)
                .where_logs(
                    LogFilter::all()
                        .and_address(&filter_addresses)
                        .unwrap()
                        .and_topic0(self.topic0s.clone())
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
                    "HyperSync query failed for pool {} on chain {} from block {from_block}",
                    self.state.pool_address, self.chain_id
                )
            })?;

            let archive_tip = response.archive_height.unwrap_or(from_block);
            let next_block = response.next_block.max(from_block);

            let mut events: Vec<ProcessableEvent> = Vec::with_capacity(response.data.len());
            for data in response.data {
                events.push(
                    ProcessableEvent::new(&self.decoder, data)
                        .context("Could not decode Velodrome event")?,
                );
            }

            // The factory emits PoolCreated for every pool it deploys, the ALM
            // factory emits StrategyCreated for every pool's strategy, and the ALM
            // core singleton emits Rebalance for every pool's strategy; keep only
            // this worker's pool so we don't persist entities for the others.
            let pool = self.state.pool_address;
            let pool_created_selector = self.pool_created_selector;
            let strategy_created_selector = self.strategy_created_selector;
            let rebalance_selector = self.rebalance_selector;
            events.retain(|event| {
                if event.selector == pool_created_selector {
                    return matches!(event.get_data_address(0), Ok(created) if created == pool);
                }
                if event.selector == strategy_created_selector {
                    return matches!(decode_strategy_created(event), Ok((strategy_pool, _, _)) if strategy_pool == pool);
                }
                if event.selector == rebalance_selector {
                    return matches!(decode_rebalance(event), Ok((rebalance_pool, _, _)) if rebalance_pool == pool);
                }
                true
            });

            let events_processed = events.len();

            let mut batch = self.db.begin_batch(self.chain_id).await?;
            if !events.is_empty() {
                self.processor
                    .process(&mut batch, events)
                    .await
                    .context("Could not process events batch")?;
            }

            // ALM LP-wrappers created in this batch were not in the address filter
            // when the batch was queried (they are only known after processing), so
            // their share Transfers over this window — including the createStrategy
            // deposit's initial mint, emitted in the same block — were never
            // fetched. Re-query just those wrappers over the exact committed window
            // [from_block, next_block) and process them into the same batch, so the
            // share state commits atomically with the checkpoint. Processing them
            // after StrategyCreated also resolves ordering: the initial mint's log
            // precedes StrategyCreated in the tx, so its strategy exists only now.
            let new_wrappers = self.processor.take_newly_created_alm_wrappers();
            if !new_wrappers.is_empty() {
                let supplementary_query = Query::new()
                    .from_block(from_block)
                    .to_block_excl(next_block)
                    .where_logs(
                        LogFilter::all()
                            .and_address(&new_wrappers)
                            .unwrap()
                            .and_topic0(vec![self.transfer_topic0.clone()])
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

                let supplementary_response =
                    self.hypersync
                        .get_events(supplementary_query)
                        .await
                        .with_context(|| {
                            format!(
                                "Supplementary ALM wrapper query failed for pool {} on chain {} from block {from_block}",
                                self.state.pool_address, self.chain_id
                            )
                        })?;

                let mut supplementary_events: Vec<ProcessableEvent> =
                    Vec::with_capacity(supplementary_response.data.len());
                for data in supplementary_response.data {
                    supplementary_events.push(
                        ProcessableEvent::new(&self.decoder, data)
                            .context("Could not decode supplementary ALM wrapper event")?,
                    );
                }

                if !supplementary_events.is_empty() {
                    self.processor
                        .process(&mut batch, supplementary_events)
                        .await
                        .context("Could not process supplementary ALM wrapper events batch")?;
                }
            }

            let new_checkpoint = if next_block > 0 {
                (next_block - 1) as i64
            } else {
                0
            };
            batch.set_pool_checkpoint(pool, new_checkpoint).await?;
            batch.commit().await?;
            self.state.last_indexed_block = new_checkpoint;

            let lag = archive_tip.saturating_sub(next_block);
            tracing::info!(
                "Indexed batch for pool {pool} on chain {} from block {from_block} to {new_checkpoint} ({events_processed} events, archive tip {archive_tip}, lag {lag})",
                self.chain_id
            );

            if next_block >= archive_tip {
                tracing::info!(
                    "Pool {pool} on chain {} caught up to archive tip at block {}, sleeping for {}s",
                    self.chain_id,
                    self.state.last_indexed_block,
                    self.poll_interval.as_secs()
                );
                sleep(self.poll_interval).await;
            }
        }
    }

    async fn seek_to_pool_creation(&mut self) -> anyhow::Result<()> {
        let factories = self.factory_addresses.clone();
        let mut from = self.start_block;
        let mut creation_block: Option<u64> = None;
        let mut archive_tip = 0u64;

        loop {
            let query = Query::new()
                .from_block(from)
                .where_logs(
                    LogFilter::all()
                        .and_address(&factories)
                        .unwrap()
                        .and_topic0([self.pool_created_topic0.clone()])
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
                    "Could not scan factories {:?} for pool {} creation on chain {} from block {from}",
                    self.factory_addresses, self.state.pool_address, self.chain_id
                )
            })?;

            if let Some(tip) = response.archive_height {
                archive_tip = tip;
            }
            let next_block = response.next_block;

            for data in response.data {
                let event = ProcessableEvent::new(&self.decoder, data)
                    .context("Could not decode PoolCreated event during seek")?;
                let created = event
                    .get_data_address(0)
                    .context("Could not read pool address from PoolCreated event")?;
                if created == self.state.pool_address {
                    creation_block = Some(event.block_number);
                    break;
                }
            }

            if creation_block.is_some() || next_block <= from || from >= archive_tip {
                break;
            }
            from = next_block;
        }

        let checkpoint = match creation_block {
            Some(block) => block.saturating_sub(1) as i64,
            None => archive_tip.saturating_sub(1) as i64,
        };

        if checkpoint <= self.state.last_indexed_block {
            return Ok(());
        }

        let mut batch = self.db.begin_batch(self.chain_id).await?;
        batch
            .set_pool_checkpoint(self.state.pool_address, checkpoint)
            .await?;
        batch.commit().await?;
        self.state.last_indexed_block = checkpoint;

        tracing::info!(
            "Seeked pool {} on chain {} to block {checkpoint} (creation {:?})",
            self.state.pool_address,
            self.chain_id,
            creation_block
        );
        Ok(())
    }
}
