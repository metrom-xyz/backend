use std::collections::HashMap;

use alloy::primitives::{B256, I256, U256};
use anyhow::Context;
use hypersync_client::{
    Decoder,
    format::FixedSizeData,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use metrom_commons::types::address::Address;

use crate::{
    db::AtomicDb,
    utils::{EventData, fee_adjusted_amount, get_direct_position_id},
};

const INCREASE_LIQUIDITY_TOPIC0: &str =
    "0x3067048beee31b25b2f1681f88dac838c8bba36af25bfb2b7cf7473a5847e35f";
const DECREASE_LIQUIDITY_TOPIC0: &str =
    "0x26f6a048ee9138f2c0ce266f322cb99228e8d619ae2bff30c67f8dcf9d2377b4";
const TRANSFER_TOPIC0: &str = "0xddf252ad1be2c89b69c2b068fc378daa952ba7f163c4a11628f55a4df523b3ef";
const INITIALIZED_TOPIC0: &str =
    "0x98636036cb66a9c19a37435efc1e90142190214e8abeb821bdba3f2990dd4c95";
const SWAP_TOPIC0: &str = "0xc42079f94a6350d7e6235f29174924f928cc2ac818eb64fed8004e115fbcca67";
const MINT_TOPIC0: &str = "0x7a53080ba414158be7ec69b987b5fb7d07dee101fe85488f0853ae16239d0bde";
const BURN_TOPIC0: &str = "0x0c396cd989a39f4459b5fa1aed6a9a8dcdbc45908acfd67e028cd568da98982c";
const SYNC_TOPIC0: &str = "0xcf2aa50876cdfbb541206f89af0ee78d44a2abf8d328e37fa4917f982149848a";

#[derive(PartialEq, Eq, Hash)]
struct DirectPositionKey {
    liquidity: U256,
    amount_0: U256,
    amount_1: U256,
}

struct DirectPositionMetadata {
    pool: Address,
    lower_tick: i32,
    upper_tick: i32,
}

#[derive(Default)]
struct TxContext {
    nft_direct_mints: HashMap<DirectPositionKey, DirectPositionMetadata>,
    nft_direct_burns: HashMap<DirectPositionKey, DirectPositionMetadata>,
    nft_transfer_tos: HashMap<B256, Address>,
}

pub struct PoolAndNftPositionManagerIndexer {
    hypersync_client: hypersync_client::Client,
    nft_position_manager_address: Address,
    decoder: Decoder,
    tx_context: HashMap<FixedSizeData<32>, TxContext>,
}

impl PoolAndNftPositionManagerIndexer {
    pub fn new(
        hypersync_client: hypersync_client::Client,
        nft_position_manager_address: Address,
    ) -> Self {
        Self {
            hypersync_client,
            nft_position_manager_address,
            decoder: Decoder::from_signatures(&[
                // NFT position manager
                "IncreaseLiquidity(uint256 indexed tokenId, uint128 liquidity, uint256 amount0, uint256 amount1)",
                "DecreaseLiquidity(uint256 indexed tokenId, uint128 liquidity, uint256 amount0, uint256 amount1)",
                "Transfer(address indexed from, address indexed to, uint256 indexed tokenId)",
                // Pool
                "Initialize(uint160 sqrtPriceX96, int24 tick)",
                "Swap(address indexed sender, address indexed recipient, int256 amount0, int256 amount1, uint160 sqrtPriceX96, uint128 liquidity, int24 tick)",
                "Mint(address recipient, address indexed owner, int24 indexed tickLower, int24 indexed tickUpper, uint128 amount, uint256 amount0, uint256 amount1)",
                "Burn(address indexed owner, int24 indexed tickLower, int24 indexed tickUpper, uint128 amount, uint256 amount0, uint256 amount1)",
                "Sync(uint256 reserve0, uint256 reserve1)",
            ])
            .unwrap(),
            tx_context: HashMap::new()
        }
    }

    pub async fn index(
        &mut self,
        db: &mut AtomicDb,
        mut from_block: u64,
        to_block: u64,
    ) -> anyhow::Result<u64> {
        let mut filtered_addresses = db
            .get_all_pool_addresses()
            .await
            .with_context(|| format!("Could not get all pool addresses"))?;
        filtered_addresses.push(self.nft_position_manager_address);

        let mut archive_height = 0;

        while from_block < to_block {
            let query = Query::new()
                .from_block(from_block)
                .to_block_excl(to_block)
                .where_logs(
                    LogFilter::all()
                        .and_address(&filtered_addresses)
                        .unwrap()
                        .and_topic0([
                            INITIALIZED_TOPIC0,
                            INCREASE_LIQUIDITY_TOPIC0,
                            DECREASE_LIQUIDITY_TOPIC0,
                            TRANSFER_TOPIC0,
                            SWAP_TOPIC0,
                            MINT_TOPIC0,
                            BURN_TOPIC0,
                            SYNC_TOPIC0,
                        ])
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

            let events = self.hypersync_client.get_events(query).await.unwrap();
            let events_amount = events.data.len();
            archive_height = events
                .archive_height
                .context("Could not extract archive height from HyperSync response")?;

            for event in events.data {
                let event_data =
                    EventData::new(&self.decoder, event).context("Could not decode event data")?;

                let address = event_data.address;
                let timestamp = event_data.timestamp;
                let tx_hash = event_data.tx_hash.clone();
                let log_index = event_data.log_index;

                match event_data.selector.to_string().as_str() {
                    INITIALIZED_TOPIC0 => {
                        self
                            .process_initialized(db, event_data)
                            .await
                            .with_context(||
                                format!("Could not process pool initialized event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                            )?;
                        tracing::debug!(
                            "Initialize event successfully processed for pool {address} at {timestamp}"
                        );
                    }
                    MINT_TOPIC0 => {
                        self.process_mint(db, event_data).await.with_context(||
                            format!("Could not process mint event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!(
                            "Mint event successfully processed for pool {address} at {timestamp}"
                        );
                    }
                    INCREASE_LIQUIDITY_TOPIC0 => {
                        self.process_increase_liquidity(db, event_data).await.with_context(||
                            format!("Could not process increase liquidity event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!(
                            "Increase liquidity event successfully processed at {timestamp}"
                        );
                    }
                    BURN_TOPIC0 => {
                        self.process_burn(db, event_data).await.with_context(||
                            format!("Could not process burn event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!(
                            "Burn event successfully processed for pool {address} at {timestamp}"
                        );
                    }
                    DECREASE_LIQUIDITY_TOPIC0 => {
                        self.process_decrease_liquidity(db, event_data).await.with_context(||
                            format!("Could not process decrease liquidity event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!(
                            "Decrease liquidity event successfully processed at {timestamp}"
                        );
                    }
                    SWAP_TOPIC0 => {
                        self.process_swap(db, event_data).await.with_context(||
                            format!("Could not process swap event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!(
                            "Swap event successfully processed for pool {address} at {timestamp}"
                        );
                    }
                    TRANSFER_TOPIC0 => {
                        self.process_transfer(event_data).await.with_context(||
                            format!("Could not process transfer event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!("Transfer event successfully processed at {timestamp}");
                    }
                    SYNC_TOPIC0 => {
                        self.process_sync(db, event_data).await.with_context(||
                            format!("Could not process sync event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                        tracing::debug!(
                            "Sync event successfully processed for pool {address} at {timestamp}"
                        );
                    }
                    other => {
                        anyhow::bail!(
                            "Received unknown and unhandled event with topic 0 {other} at {timestamp}, with transaction hash {tx_hash} and log index {log_index}"
                        )
                    }
                }
            }

            tracing::info!(
                "{} events processed for pools and NFPM in block range {} to {}",
                events_amount,
                from_block,
                events.next_block - 1
            );

            from_block = events.next_block;
        }

        // reset tx context
        self.tx_context = HashMap::new();

        Ok(archive_height)
    }

    async fn process_initialized(
        &self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<Address> {
        let address = event_data.address;

        let sqrt_price_x96: U256 = event_data
            .body
            .get(0)
            .context("No 0 index entry in body topics for pool initialized event")?
            .as_uint()
            .context("Could not convert sqrt price x96 to unsigned int in pool initialized event")?
            .0;

        let tick: I256 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for pool initialized event")?
            .as_int()
            .context("Could not convert tick to signed int in pool initialized event")?
            .0;
        let tick: i32 = tick
            .try_into()
            .with_context(|| format!("Could not convert tick value {tick} to i32"))?;

        let mut pool = db
            .get_pool_or_throw(address)
            .await
            .with_context(|| format!("Could not find pool with id {address} in the database"))?;

        pool.update_tick(tick);
        pool.update_sqrt_price_x96(sqrt_price_x96);

        db.update_pool(&event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with address {address}"))?;

        Ok(address)
    }

    async fn process_increase_liquidity(
        &mut self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<()> {
        let token_id: B256 = event_data
            .indexed
            .get(0)
            .context("No 0 index entry in indexed topics for increase liquidity event")?
            .as_uint()
            .context("Could not convert token id to unsigned int in increase liquidity event")?
            .0
            .into();

        let liquidity = event_data
            .body
            .get(0)
            .context("No 0 index entry in body topics for increase liquidity event")?
            .as_uint()
            .context("Could not convert liquidity to unsigned int in increase liquidity event")?
            .0;

        let amount_0 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for increase liquidity event")?
            .as_uint()
            .context("Could not convert amount - to unsigned int in increase liquidity event")?
            .0;

        let amount_1 = event_data
            .body
            .get(2)
            .context("No 1 index entry in body topics for increase liquidity event")?
            .as_uint()
            .context("Could not convert amount - to unsigned int in increase liquidity event")?
            .0;

        let tx_context = self.tx_context.get(&event_data.tx_hash);

        if tx_context.is_none() {
            // We end up here on a NFT position mint without an associated underlying direct mint: the likely
            // cause is a mint on an invalid pool (ERC20 token resolution related). In this case the decrease
            // liquidity event is still handled as it's not linked to a specific pool, but there's no underlying
            // direct pool mint, so we ignore.
            return Ok(());
        }

        let tx_context = tx_context.unwrap();
        let associated_direct_mint = tx_context.nft_direct_mints.get(&DirectPositionKey {
            liquidity,
            amount_0,
            amount_1,
        });

        if associated_direct_mint.is_none() {
            // We end up here on a NFT position mint without an associated underlying direct mint: the likely
            // cause is a mint on an invalid pool (ERC20 token resolution related). In this case the decrease
            // liquidity event is still handled as it's not linked to a specific pool, but there's no underlying
            // direct pool mint, so we ignore.
            return Ok(());
        }

        let associated_direct_mint = associated_direct_mint.unwrap();

        let owner = tx_context.nft_transfer_tos.get(&token_id);

        let mut position = db
            .get_or_create_position(
                &event_data,
                associated_direct_mint.pool,
                token_id,
                associated_direct_mint.lower_tick,
                associated_direct_mint.upper_tick,
                false,
            )
            .await
            .with_context(|| format!("Could not get or create NFT position with id {token_id}"))?;

        if let Some(owner) = owner {
            position.update_owner(*owner);
        }

        position.increase_liquidity(liquidity).with_context(|| {
            format!(
                "Could not add {} liquidity to NFT position with id {} (was {})",
                liquidity,
                token_id,
                position.liquidity()
            )
        })?;

        db.update_position(&event_data, position)
            .await
            .with_context(|| {
                format!("Could not update NFT position with id {token_id} in the database")
            })?;

        Ok(())
    }

    async fn process_decrease_liquidity(
        &self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<()> {
        let token_id: B256 = event_data
            .indexed
            .get(0)
            .context("No 0 index entry in indexed topics for decrease liquidity event")?
            .as_uint()
            .context("Could not convert token id to unsigned int in decrease liquidity event")?
            .0
            .into();

        let liquidity: U256 = event_data
            .body
            .get(0)
            .context("No 0 index entry in body topics for decrease liquidity event")?
            .as_uint()
            .context("Could not convert liquidity to unsigned int in decrease liquidity event")?
            .0
            .into();

        let amount_0 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for decrease liquidity event")?
            .as_uint()
            .context("Could not convert amount - to unsigned int in decrease liquidity event")?
            .0;

        let amount_1 = event_data
            .body
            .get(2)
            .context("No 1 index entry in body topics for decrease liquidity event")?
            .as_uint()
            .context("Could not convert amount - to unsigned int in decrease liquidity event")?
            .0;

        let associated_direct_burn =
            self.tx_context
                .get(&event_data.tx_hash)
                .and_then(|tx_context| {
                    tx_context.nft_direct_burns.get(&DirectPositionKey {
                        liquidity,
                        amount_0,
                        amount_1,
                    })
                });

        if associated_direct_burn.is_none() {
            // We end up here on a NFT position burn without an associated underlying direct burn: the likely
            // cause is a burn on an invalid pool (ERC20 token resolution related). In this case the decrease
            // liquidity event is still handled as it's not linked to a specific pool, but there's no underlying
            // direct pool burn, so we ignore.
            return Ok(());
        }

        let mut position = db
            .get_nft_position_or_throw(token_id)
            .await
            .with_context(|| {
                format!("Could not find NFT position with id {token_id} in the database")
            })?;

        position.decrease_liquidity(liquidity).with_context(|| {
            format!(
                "Could not remove {} liquidity from NFT position with id {}: underflow (was {})",
                liquidity,
                token_id,
                position.liquidity()
            )
        })?;

        db.update_position(&event_data, position)
            .await
            .with_context(|| {
                format!("Could not update NFT position with id {token_id} in the database")
            })?;

        Ok(())
    }

    async fn process_mint(
        &mut self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<()> {
        let pool_address = event_data.address;

        let owner: Address = event_data
            .indexed
            .get(0)
            .context("No 0 index entry in indexed topics for mint event")?
            .as_address()
            .context("Could not convert owner to address in mint event")?
            .0
            .into();

        let lower_tick_idx = event_data
            .indexed
            .get(1)
            .context("No 1 index entry in indexed topics for mint event")?
            .as_int()
            .context("Could not convert lower tick to signed int in mint event")?
            .0;
        let lower_tick_idx: i32 = lower_tick_idx
            .try_into()
            .with_context(|| format!("Could not convert lower tick {lower_tick_idx} to i32"))?;

        let upper_tick_idx = event_data
            .indexed
            .get(2)
            .context("No 2 index entry in indexed topics for mint event")?
            .as_int()
            .context("Could not convert upper tick to signed int in mint event")?
            .0;
        let upper_tick_idx: i32 = upper_tick_idx
            .try_into()
            .with_context(|| format!("Could not convert upper tick {upper_tick_idx} to i32"))?;

        let liquidity: U256 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for mint event")?
            .as_uint()
            .context("Could not convert liquidity to unsigned int in mint event")?
            .0
            .into();

        let amount_0: U256 = event_data
            .body
            .get(2)
            .context("No 2 index entry in body topics for mint event")?
            .as_uint()
            .context("Could not convert amount0 to unsigned int in mint event")?
            .0
            .into();

        let amount_1: U256 = event_data
            .body
            .get(3)
            .context("No 3 index entry in body topics for mint event")?
            .as_uint()
            .context("Could not convert amount1 to unsigned int in mint event")?
            .0
            .into();

        let mut pool = db.get_pool_or_throw(pool_address).await.with_context(|| {
            format!("Could not find pool with id {pool_address} in the database")
        })?;

        pool.increase_token_0_tvl(amount_0).with_context(|| {
            format!(
                "Could not add {} TVL to token 0 to pool with id {} (was {})",
                amount_0,
                pool.id(),
                pool.token_0_tvl()
            )
        })?;
        pool.increase_token_1_tvl(amount_1).with_context(|| {
            format!(
                "Could not add {} TVL to token 1 to pool with id {} (was {})",
                amount_1,
                pool.id(),
                pool.token_1_tvl()
            )
        })?;

        if lower_tick_idx <= pool.tick() && upper_tick_idx > pool.tick() {
            pool.increase_liquidity(liquidity).with_context(|| {
                format!(
                    "Could not add {} liquidity to pool with id {} (was {})",
                    liquidity,
                    pool.id(),
                    pool.liquidity()
                )
            })?;
        }

        db.update_pool(&event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with id {pool_address} on mint"))?;

        let liquidity_i256: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity {liquidity} to I256"))?;

        let mut lower_tick = db
            .get_or_create_tick(&event_data, pool_address, lower_tick_idx)
            .await?;
        lower_tick
            .increase_liquidity_gross(liquidity)
            .with_context(|| {
                format!(
                    "Could not add {} liquidity gross to tick {} on pool with id {} (was {})",
                    liquidity,
                    lower_tick_idx,
                    pool_address,
                    lower_tick.liquidity_gross()
                )
            })?;
        lower_tick
            .increase_liquidity_net(liquidity_i256)
            .with_context(|| {
                format!(
                    "Could not add {} liquidity net to tick {} on pool with id {} (was {})",
                    liquidity,
                    lower_tick_idx,
                    pool_address,
                    lower_tick.liquidity_net()
                )
            })?;
        db.update_tick(&event_data, pool_address, lower_tick)
            .await
            .with_context(|| format!(
                "Could not update lower tick {lower_tick_idx} on pool with id {pool_address} in the database"
            ))?;

        let mut upper_tick = db
            .get_or_create_tick(&event_data, pool_address, upper_tick_idx)
            .await?;
        upper_tick
            .increase_liquidity_gross(liquidity)
            .with_context(|| {
                format!(
                    "Could not add {} liquidity gross to tick {} on pool with id {} (was {})",
                    liquidity,
                    upper_tick_idx,
                    pool_address,
                    upper_tick.liquidity_gross()
                )
            })?;
        upper_tick
            .decrease_liquidity_net(liquidity_i256)
            .with_context(|| {
                format!(
                    "Could not subtract {} liquidity net to tick {} on pool with id {} (was {})",
                    liquidity,
                    upper_tick_idx,
                    pool_address,
                    upper_tick.liquidity_net()
                )
            })?;
        db.update_tick(&event_data, pool_address, upper_tick)
            .await
            .with_context(|| format!(
                "Could not update upper tick {upper_tick_idx} on pool with id {pool_address} in the database"
            ))?;

        let position_id = get_direct_position_id(owner, lower_tick_idx, upper_tick_idx);

        if owner == self.nft_position_manager_address {
            // this direct mint is linked with an NFT position mint
            self.tx_context
                .entry(event_data.tx_hash.clone())
                .or_default()
                .nft_direct_mints
                .insert(
                    DirectPositionKey {
                        liquidity,
                        amount_0,
                        amount_1,
                    },
                    DirectPositionMetadata {
                        pool: pool_address,
                        lower_tick: lower_tick_idx,
                        upper_tick: upper_tick_idx,
                    },
                );
        } else {
            let mut position = db
                .get_or_create_position(
                    &event_data,
                    pool_address,
                    position_id,
                    lower_tick_idx,
                    upper_tick_idx,
                    true,
                )
                .await
                .with_context(|| {
                    format!("Could not get or create direct position with id {position_id}")
                })?;

            position.increase_liquidity(liquidity).with_context(|| {
                format!(
                    "Could not add {} liquidity to direct position with id {} (was {})",
                    liquidity,
                    position_id,
                    position.liquidity()
                )
            })?;

            db.update_position(&event_data, position)
                .await
                .with_context(|| {
                    format!(
                        "Could not update direct position with id {position_id} in the database"
                    )
                })?;
        }

        Ok(())
    }

    async fn process_burn(
        &mut self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<()> {
        let pool_address = event_data.address;

        let owner: Address = event_data
            .indexed
            .get(0)
            .context("No 0 index entry in indexed topics for burn event")?
            .as_address()
            .context("Could not convert owner to address in burn event")?
            .0
            .into();

        let lower_tick_idx = event_data
            .indexed
            .get(1)
            .context("No 1 index entry in indexed topics for burn event")?
            .as_int()
            .context("Could not convert lower tick to signed int in burn event")?
            .0;
        let lower_tick_idx: i32 = lower_tick_idx
            .try_into()
            .with_context(|| format!("Could not convert lower tick {lower_tick_idx} to i32"))?;

        let upper_tick_idx = event_data
            .indexed
            .get(2)
            .context("No 2 index entry in indexed topics for burn event")?
            .as_int()
            .context("Could not convert upper tick to signed int in burn event")?
            .0;
        let upper_tick_idx: i32 = upper_tick_idx
            .try_into()
            .with_context(|| format!("Could not convert upper tick {upper_tick_idx} to i32"))?;

        let liquidity: U256 = event_data
            .body
            .get(0)
            .context("No 0 index entry in body topics for burn event")?
            .as_uint()
            .context("Could not convert liquidity to unsigned int in burn event")?
            .0
            .into();

        let amount_0: U256 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for burn event")?
            .as_uint()
            .context("Could not convert amount 0 to unsigned int in burn event")?
            .0
            .into();

        let amount_1: U256 = event_data
            .body
            .get(2)
            .context("No 2 index entry in body topics for burn event")?
            .as_uint()
            .context("Could not convert amount 1 to unsigned int in burn event")?
            .0
            .into();

        let mut pool = db.get_pool_or_throw(pool_address).await.with_context(|| {
            format!("Could not find pool with id {pool_address} in the database")
        })?;

        pool.decrease_token_0_tvl(amount_0).with_context(|| {
            format!(
                "Could not subtract {} TVL to token 0 to pool with id {} (was {})",
                amount_0,
                pool.id(),
                pool.token_0_tvl()
            )
        })?;
        pool.decrease_token_1_tvl(amount_1).with_context(|| {
            format!(
                "Could not subtract {} TVL to token 1 to pool with id {} (was {})",
                amount_1,
                pool.id(),
                pool.token_1_tvl()
            )
        })?;

        if lower_tick_idx <= pool.tick() && upper_tick_idx > pool.tick() {
            pool.decrease_liquidity(liquidity).with_context(|| {
                format!(
                    "Could not subtract {} liquidity to pool with id {} (was {})",
                    liquidity,
                    pool.id(),
                    pool.liquidity()
                )
            })?;
        }

        db.update_pool(&event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with id {pool_address} on burn"))?;

        let liquidity_i256: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity {liquidity} to I256"))?;

        let mut lower_tick = db
            .get_or_create_tick(&event_data, pool_address, lower_tick_idx)
            .await?;
        lower_tick
            .decrease_liquidity_gross(liquidity)
            .with_context(|| {
                format!(
                    "Could not subtract {} liquidity gross to tick {} on pool with id {} (was {})",
                    liquidity,
                    lower_tick_idx,
                    pool_address,
                    lower_tick.liquidity_gross()
                )
            })?;
        lower_tick
            .decrease_liquidity_net(liquidity_i256)
            .with_context(|| {
                format!(
                    "Could not subtract {} liquidity net to tick {} on pool with id {} (was {})",
                    liquidity,
                    lower_tick_idx,
                    pool_address,
                    lower_tick.liquidity_net()
                )
            })?;
        db.update_tick(&event_data, pool_address, lower_tick)
            .await.with_context(|| format!(
                "Could not update lower tick {lower_tick_idx} on pool with id {pool_address} in the database"
            ))?;

        let mut upper_tick = db
            .get_or_create_tick(&event_data, pool_address, upper_tick_idx)
            .await?;
        upper_tick
            .decrease_liquidity_gross(liquidity)
            .with_context(|| {
                format!(
                    "Could not subtract {} liquidity gross to tick {} on pool with id {} (was {})",
                    liquidity,
                    upper_tick_idx,
                    pool_address,
                    upper_tick.liquidity_gross()
                )
            })?;
        upper_tick
            .increase_liquidity_net(liquidity_i256)
            .with_context(|| {
                format!(
                    "Could not add {} liquidity net to tick {} on pool with id {} (was {})",
                    liquidity,
                    upper_tick_idx,
                    pool_address,
                    upper_tick.liquidity_net()
                )
            })?;
        db.update_tick(&event_data, pool_address, upper_tick)
            .await
            .with_context(|| format!(
                "Could not update upper tick {upper_tick_idx} on pool with id {pool_address} in the database"
            ))?;

        if owner == self.nft_position_manager_address {
            // this direct burn is linked with an NFT position burn
            self.tx_context
                .entry(event_data.tx_hash.clone())
                .or_default()
                .nft_direct_burns
                .insert(
                    DirectPositionKey {
                        liquidity,
                        amount_0,
                        amount_1,
                    },
                    DirectPositionMetadata {
                        pool: pool_address,
                        lower_tick: lower_tick_idx,
                        upper_tick: upper_tick_idx,
                    },
                );
        } else {
            let position_id = get_direct_position_id(owner, lower_tick_idx, upper_tick_idx);

            let mut position = db
                .get_direct_position_or_throw(pool_address, position_id)
                .await
                .with_context(|| {
                    format!(
                        "Could not find position with id {position_id} on pool with id {pool_address}"
                    )
                })?;

            position.decrease_liquidity(liquidity).with_context(|| {
                format!(
                    "Could not remove {} liquidity from NFT position with id {}: underflow (was {})",
                    liquidity,
                    position_id,
                    position.liquidity()
                )
            })?;

            db.update_position(&event_data, position)
                .await
                .with_context(|| {
                    format!("Could not update NFT position with id {position_id} in the database")
                })?;
        }

        Ok(())
    }

    async fn process_swap(
        &mut self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<()> {
        let pool_address = event_data.address;

        let amount_0 = event_data
            .body
            .get(0)
            .context("No 0 index entry in body topics for swap event")?
            .as_int()
            .context("Could not convert amount 0 to unsigned int in swap event")?
            .0;

        let amount_1 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for swap event")?
            .as_int()
            .context("Could not convert amount 1 to unsigned int in swap event")?
            .0;

        let sqrt_price_x96: U256 = event_data
            .body
            .get(2)
            .context("No 2 index entry in body topics for swap event")?
            .as_uint()
            .context("Could not convert sqrt price x96 to unsigned int in swap event")?
            .0
            .into();

        let liquidity: U256 = event_data
            .body
            .get(3)
            .context("No 3 index entry in body topics for swap event")?
            .as_uint()
            .context("Could not convert liquidity to unsigned int in swap event")?
            .0
            .into();

        let tick = event_data
            .body
            .get(4)
            .context("No 4 index entry in body topics for swap event")?
            .as_int()
            .context("Could not convert tick to signed int in swap event")?
            .0;
        let tick = tick
            .try_into()
            .with_context(|| format!("Could not convert tick {tick} to i32"))?;

        let mut pool = db.get_pool_or_throw(pool_address).await.with_context(|| {
            format!("Could not find pool with id {pool_address} in the database")
        })?;

        let adjusted_amount_0 = fee_adjusted_amount(amount_0, pool.fee());
        let adjusted_amount_1 = fee_adjusted_amount(amount_1, pool.fee());

        if adjusted_amount_0.is_positive() {
            let adjusted_amount_0: U256 = adjusted_amount_0.try_into().unwrap();
            let adjusted_amount_1: U256 = (-adjusted_amount_1).try_into().unwrap();

            pool.increase_token_0_tvl(adjusted_amount_0)
                .with_context(|| {
                    format!(
                        "Could not add {} TVL to token 0 to pool with id {} (was {})",
                        adjusted_amount_0,
                        pool.id(),
                        pool.token_0_tvl()
                    )
                })?;
            pool.decrease_token_1_tvl(adjusted_amount_1)
                .with_context(|| {
                    format!(
                        "Could not subtract {} TVL to token 1 to pool with id {} (was {})",
                        adjusted_amount_1,
                        pool.id(),
                        pool.token_1_tvl()
                    )
                })?;
        } else {
            let adjusted_amount_0: U256 = (-adjusted_amount_0).try_into().unwrap();
            let adjusted_amount_1: U256 = adjusted_amount_1.try_into().unwrap();

            pool.decrease_token_0_tvl(adjusted_amount_0)
                .with_context(|| {
                    format!(
                        "Could not subtract {} TVL to token 0 to pool with id {} (was {})",
                        adjusted_amount_0,
                        pool.id(),
                        pool.token_0_tvl()
                    )
                })?;
            pool.increase_token_1_tvl(adjusted_amount_1)
                .with_context(|| {
                    format!(
                        "Could not add {} TVL to token 1 to pool with id {} (was {})",
                        adjusted_amount_1,
                        pool.id(),
                        pool.token_1_tvl()
                    )
                })?;
        }

        pool.update_liquidity(liquidity);
        pool.update_tick(tick);
        pool.update_sqrt_price_x96(sqrt_price_x96);

        db.update_pool(&event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with id {pool_address} on burn"))?;

        Ok(())
    }

    async fn process_transfer(&mut self, event_data: EventData) -> anyhow::Result<()> {
        let to: Address = event_data
            .indexed
            .get(1)
            .context("No 1 index entry in indexed topics for swap event")?
            .as_address()
            .context("Could not convert to to address in transfer event")?
            .into();

        let token_id: B256 = event_data
            .indexed
            .get(2)
            .context("No 2 index entry in indexed topics for swap event")?
            .as_uint()
            .context("Could not convert token id to unsigned int in transfer event")?
            .0
            .into();

        self.tx_context
            .entry(event_data.tx_hash.clone())
            .or_default()
            .nft_transfer_tos
            .insert(token_id, to);

        Ok(())
    }

    async fn process_sync(
        &mut self,
        db: &mut AtomicDb,
        event_data: EventData,
    ) -> anyhow::Result<()> {
        let pool_address = event_data.address;

        let reserve_0 = event_data
            .body
            .get(0)
            .context("No 0 index entry in body topics for sync event")?
            .as_uint()
            .context("Could not convert reserve 0 to unsigned int in sync event")?
            .0;

        let reserve_1 = event_data
            .body
            .get(1)
            .context("No 1 index entry in body topics for sync event")?
            .as_uint()
            .context("Could not convert reserve 1 to unsigned int in sync event")?
            .0;

        let mut pool = db.get_pool_or_throw(pool_address).await.with_context(|| {
            format!("Could not find pool with id {pool_address} in the database")
        })?;

        pool.update_token_0_tvl(reserve_0);
        pool.update_token_1_tvl(reserve_1);

        db.update_pool(&event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with id {pool_address} on busyncrn"))?;

        Ok(())
    }
}
