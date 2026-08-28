use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{B256, I256, b256};
use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::{HyperSyncProcessor, ProcessableEvent};

pub mod alm_transfer;
pub mod burn;
pub mod decrease_liquidity;
pub mod increase_liquidity;
pub mod initialized;
pub mod mint;
pub mod pool_created;
pub mod rebalance;
pub mod strategy_created;
pub mod swap;
pub mod transfer;

use crate::{batch_db::BatchDb, cache::Cache, db::Db};

const POOL_CREATED_TOPIC0: B256 =
    b256!("0xab0d57f0df537bb25e80245ef7748fa62353808c54d6e528a9dd20887aed9ac2");
const INITIALIZED_TOPIC0: B256 =
    b256!("0x98636036cb66a9c19a37435efc1e90142190214e8abeb821bdba3f2990dd4c95");
const MINT_TOPIC0: B256 =
    b256!("0x7a53080ba414158be7ec69b987b5fb7d07dee101fe85488f0853ae16239d0bde");
const INCREASE_LIQUIDITY_TOPIC0: B256 =
    b256!("0x3067048beee31b25b2f1681f88dac838c8bba36af25bfb2b7cf7473a5847e35f");
const BURN_TOPIC0: B256 =
    b256!("0x0c396cd989a39f4459b5fa1aed6a9a8dcdbc45908acfd67e028cd568da98982c");
const DECREASE_LIQUIDITY_TOPIC0: B256 =
    b256!("0x26f6a048ee9138f2c0ce266f322cb99228e8d619ae2bff30c67f8dcf9d2377b4");
const SWAP_TOPIC0: B256 =
    b256!("0xc42079f94a6350d7e6235f29174924f928cc2ac818eb64fed8004e115fbcca67");
const TRANSFER_TOPIC0: B256 =
    b256!("0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef");
const STRATEGY_CREATED_TOPIC0: B256 =
    b256!("0xdfaaf4ccd03542e6d5554116772e411067bb50be0c46a38bba3151f97716fc45");
const REBALANCE_TOPIC0: B256 =
    b256!("0x4c341e64a1aa083bd0211de8043ed74a49fa202a0208e0d77884525df65c0cfb");

#[derive(PartialEq, Eq, Hash, Debug)]
struct DirectPositionKey {
    liquidity: I256,
    amount_0: I256,
    amount_1: I256,
}

#[derive(Debug)]
struct DirectPositionMetadata {
    pool: Address,
    lower_tick: i32,
    upper_tick: i32,
}

#[derive(Debug)]
struct MintedPosition {
    nft_position_manager: Address,
    token_id: B256,
    lower_tick: i32,
    upper_tick: i32,
    liquidity: I256,
}

#[derive(Debug, Default)]
struct TxContext {
    current_hash: B256,
    nft_direct_mints: HashMap<DirectPositionKey, DirectPositionMetadata>,
    nft_mints: HashMap<(Address, B256), Address>,
    minted_positions: Vec<MintedPosition>,
}

impl TxContext {
    pub fn on_processing_event(&mut self, event: &ProcessableEvent) {
        if self.current_hash == event.tx_hash {
            return;
        }

        self.current_hash = event.tx_hash;
        self.nft_direct_mints = HashMap::new();
        self.nft_mints = HashMap::new();
        self.minted_positions = Vec::new();
    }
}

pub struct EventsProcessor {
    cache: Cache,
    tx_context: TxContext,
    nft_position_manager_addresses: Vec<Address>,
    tick_spacing_to_fee: HashMap<i32, i32>,
    chain_adapter_client: Arc<ChainAdapterClient>,
    newly_created_alm_wrappers: Vec<Address>,
}

impl EventsProcessor {
    pub async fn new(
        chain_id: i32,
        db: &Db,
        nft_position_manager_addresses: Vec<Address>,
        tick_spacing_to_fee: HashMap<i32, i32>,
        chain_adapter_client: Arc<ChainAdapterClient>,
    ) -> anyhow::Result<Self> {
        let all_pool_addresses = db.get_all_pool_addresses(chain_id).await.with_context(|| {
            format!("Could not fetch all pool addresses from database in chain with id {chain_id}")
        })?;

        let alm_wrapper_addresses =
            db.get_all_alm_wrapper_addresses(chain_id)
                .await
                .with_context(|| {
                    format!(
                        "Could not fetch ALM wrapper addresses from database in chain with id {chain_id}"
                    )
                })?;

        Ok(Self {
            cache: Cache::new(all_pool_addresses, alm_wrapper_addresses),
            tx_context: TxContext::default(),
            nft_position_manager_addresses,
            tick_spacing_to_fee,
            chain_adapter_client,
            newly_created_alm_wrappers: Vec::new(),
        })
    }

    pub fn take_newly_created_alm_wrappers(&mut self) -> Vec<Address> {
        std::mem::take(&mut self.newly_created_alm_wrappers)
    }
}

#[async_trait::async_trait]
impl HyperSyncProcessor<BatchDb> for EventsProcessor {
    async fn get_dynamic_filtered_addresses(
        &mut self,
        _: &mut BatchDb,
    ) -> anyhow::Result<Vec<Address>> {
        Ok(self.cache.all_pool_addresses())
    }

    async fn process(
        &mut self,
        db: &mut BatchDb,
        events: Vec<ProcessableEvent>,
    ) -> anyhow::Result<()> {
        for event in &events {
            let timestamp = event.timestamp;
            let tx_hash = event.tx_hash;
            let log_index = event.log_index;

            self.tx_context.on_processing_event(event);

            db.on_processing_event(&mut self.cache, event)
                .await
                .context("Could not signal event processing to the database")?;

            match event.selector {
                POOL_CREATED_TOPIC0 => self
                    .handle_pool_created(db, event)
                    .await
                    .context("Could not process pool created event"),
                INITIALIZED_TOPIC0 => self
                    .handle_initialized(db, event)
                    .await
                    .context("Could not process pool initialized event"),
                MINT_TOPIC0 => self
                    .handle_mint(db, event)
                    .await
                    .context("Could not process pool mint event"),
                INCREASE_LIQUIDITY_TOPIC0 => self
                    .handle_increase_liquidity(db, event)
                    .await
                    .context(
                        "Could not process NFT position manager increase liquidity event"
                    ),
                BURN_TOPIC0 => self.handle_burn(db, event)
                    .await
                    .context("Could not process pool burn event"),
                DECREASE_LIQUIDITY_TOPIC0 => self.handle_decrease_liquidity(db, event)
                    .await
                    .context(
                            "Could not process NFT position manager decrease liquidity event"
                        ),
                SWAP_TOPIC0 => self.handle_swap(db, event)
                    .await
                    .context("Could not process swap event"),
                TRANSFER_TOPIC0 => {
                    // NFPM tokenId Transfer and ALM LP-wrapper share Transfer both
                    // carry this topic0; the emitting address disambiguates them.
                    if self.nft_position_manager_addresses.contains(&event.address) {
                        self.handle_transfer(db, event)
                            .await
                            .context("Could not process NFT position manager transfer event")
                    } else if self.cache.is_alm_wrapper(event.address) {
                        self.handle_alm_transfer(db, event)
                            .await
                            .context("Could not process ALM LP-wrapper transfer event")
                    } else {
                        Ok(())
                    }
                }
                STRATEGY_CREATED_TOPIC0 => self.handle_strategy_created(db, event)
                    .await
                    .context("Could not process ALM strategy created event"),
                REBALANCE_TOPIC0 => self.handle_rebalance(db, event)
                    .await
                    .context("Could not process ALM rebalance event"),
                other => Err(anyhow::anyhow!(
                    "Received unknown and unhandled event with topic 0 {other} at {timestamp}, with transaction hash {tx_hash} and log index {log_index}"
                ))
            }.with_context(|| format!(
                "Could not process event at transaction {tx_hash} at index {log_index} at timestamp {timestamp}"
            ))?;
        }

        if let Some(event) = events.last() {
            db.on_non_empty_batch_processed(&mut self.cache, event)
                .await
                .context("Could not signal non empty batch processed to database")?;
        }

        let cache_hits = self.cache.hits();
        let cache_entities_stored = self.cache.entities_stored();
        self.cache.reset_hits();

        tracing::info!(
            "{} events processed ({} cache hits, {} entities in cache)",
            events.len(),
            cache_hits,
            cache_entities_stored
        );

        Ok(())
    }
}
