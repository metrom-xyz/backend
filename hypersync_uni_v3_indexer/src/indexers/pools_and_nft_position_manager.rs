use std::{collections::HashMap, sync::Arc};

use alloy::{
    hex::ToHexExt,
    primitives::{B256, I256, U256},
    
};
use anyhow::Context;
use hypersync_client::{
    Client, Decoder, format::FixedSizeData, net_types::{BlockField, LogField, LogFilter, Query}
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{
    db::Db,
    indexers::{IndexerBundle, factory::IndexedPool},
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

#[derive(PartialEq, Eq, Hash)]
struct DirectPositionKey {
    liquidity: U256,
    amount_0: U256,
    amount_1: U256,
}

struct DirectPositionMetadata {
    event_data: EventData,
    pool: Address,
    id: B256,
    lower_tick: i32,
    upper_tick: i32
}

#[derive(Default)]
struct TxContext {
    direct_mints: HashMap<DirectPositionKey, DirectPositionMetadata>,
    transfer_tos: HashMap<B256, Address>
}

pub struct PoolAndNftPositionManagerIndexer {
    chain_id: i32,
    client: Arc<Client>,
    chain_adapter_client: Arc<ChainAdapterClient>,
    db: Arc<Db>,
    nft_position_manager_address: Address,
    pool_addresses: Vec<Address>,
    decoder: Decoder,
    tx_context: HashMap<FixedSizeData<32>, TxContext>
}

impl PoolAndNftPositionManagerIndexer {
    pub fn new(
        chain_id: i32,
        client: Arc<Client>,
        chain_adapter_client: Arc<ChainAdapterClient>,
        db: Arc<Db>,
        nft_position_manager_address: Address,
        pool_addresses: Vec<Address>,
    ) -> Self {
        Self {
            chain_id,
            client,
            chain_adapter_client,
            db,
            nft_position_manager_address,
            pool_addresses,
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
            ])
            .unwrap(),
            tx_context: HashMap::new()
        }
    }

    pub fn extend_pool_addresses(&mut self, new_pool_addresses: Vec<Address>) {
        self.pool_addresses.extend(new_pool_addresses);
    }

    pub async fn index(
        &mut self,
        from_block: u64,
        to_block: u64,
        mut indexed_pools: HashMap<Address, IndexedPool>,
    ) -> anyhow::Result<IndexerBundle<()>> {
        let mut filtered_addresses: Vec<String> = vec![];
        for address in &self.pool_addresses {
            filtered_addresses.push(address.encode_hex_with_prefix());
        }
        filtered_addresses.push(self.nft_position_manager_address.encode_hex_with_prefix());
        let filtered_addresses: Vec<&str> = filtered_addresses.iter().map(String::as_str).collect();

        let query = Query::new()
            .from_block(from_block)
            .to_block_excl(to_block)
            .where_logs(
                LogFilter::all()
                    .and_address(filtered_addresses)
                    .unwrap()
                    .and_topic0([
                        INCREASE_LIQUIDITY_TOPIC0,
                        DECREASE_LIQUIDITY_TOPIC0,
                        TRANSFER_TOPIC0,
                        INITIALIZED_TOPIC0,
                        SWAP_TOPIC0,
                        MINT_TOPIC0,
                        BURN_TOPIC0,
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

        let events = self.client.get_events(query).await.unwrap();

        for event in events.data {
            let event_data =
                EventData::new(&self.decoder, event).context("Could not decode event data")?;
            let timestamp = event_data.timestamp;
            let tx_hash = event_data.tx_hash.clone();
            let log_index = event_data.log_index;

            match event_data.selector.to_string().as_str() {
                INITIALIZED_TOPIC0 => {
                    let address = self
                        .process_initialized(event_data, &mut indexed_pools)
                        .await
                        .with_context(|| 
                            format!("Could not process pool initialized event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                        )?;
                    tracing::info!("Inserted pool with address {address}");
                }
                INCREASE_LIQUIDITY_TOPIC0 => {
                    self.process_increase_liquidity(event_data).await.with_context(|| 
                        format!("Could not process increase liquidity event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                    )?;
                    tracing::info!("Increase liquidity event successfully processed");
                }
                DECREASE_LIQUIDITY_TOPIC0 => {
                    self.process_decrease_liquidity(event_data).await.with_context(|| 
                        format!("Could not process decrease liquidity event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                    )?;
                    tracing::info!("Decrease liquidity event successfully processed");
                }
                MINT_TOPIC0 => {
                    self.process_mint(event_data).await.with_context(|| 
                        format!("Could not process mint event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                    )?;
                    tracing::info!("Mint event successfully processed");
                }
                BURN_TOPIC0 => {
                    self.process_burn(event_data).await.with_context(|| 
                        format!("Could not process burn event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                    )?;
                    tracing::info!("Burn event successfully processed");
                }
                SWAP_TOPIC0 => {
                    self.process_swap(event_data).await.with_context(|| 
                        format!("Could not process swap event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                    )?;
                    tracing::info!("Burn event successfully processed");
                }
                TRANSFER_TOPIC0 => {
                    self.process_transfer(event_data).await.with_context(|| 
                        format!("Could not process transfer event at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                    )?;
                    tracing::info!("Transfer event successfully processed");
                }
                other => {
                    anyhow::bail!("Received unknown and unhandled event with topic 0 {other} at {timestamp}, with transaction hash {tx_hash} and log index {log_index}")
                }
            }
        }

        for context in self.tx_context.values() {
            for (key, metadata) in &context.direct_mints {
                let mut position = self.db
                    .get_or_create_position(
                        self.chain_id,
                        &metadata.event_data,
                        metadata.pool,
                        metadata.id,
                        metadata.lower_tick,
                        metadata.upper_tick,
                        true
                    )
                    .await
                    .with_context(|| format!(
                        "Could not get or create direct position with id {}",
                        metadata.id
                    ))?;

                position.liquidity = position.liquidity.checked_add(key.liquidity).with_context(|| {
                    format!(
                        "Could not add {} liquidity to direct position with id {}: overflow (was {})",
                        key.liquidity, metadata.id, position.liquidity
                    )
                })?;
                
                self.db
                    .update_position(self.chain_id, &metadata.event_data, position)
                    .await
                    .with_context(|| {
                        format!("Could not update NFT position with id {} in the database", metadata.id)
                    })?;
            }
        }

        self.tx_context = HashMap::new();

        Ok(IndexerBundle {
            next_block: events.next_block,
            data: (),
        })
    }

    async fn process_initialized(
        &self,
        event_data: EventData,
        indexed_pools: &mut HashMap<Address, IndexedPool>,
    ) -> anyhow::Result<Address> {
        let address = event_data.address;
        let indexed_pool = indexed_pools
            .remove(&address)
            .with_context(|| format!("Received event for unindexed pool with address {address}"))?;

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

        self.db
            .insert_pool(
                self.chain_id,
                &event_data,
                self.chain_adapter_client.clone(),
                address,
                indexed_pool.token_0,
                indexed_pool.token_1,
                indexed_pool.fee,
                tick,
                sqrt_price_x96,
            )
            .await
            .with_context(|| format!("Could not insert pool with address {address}"))?;

        Ok(address)
    }

    async fn process_increase_liquidity(&mut self, event_data: EventData) -> anyhow::Result<()> {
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

        let mut tx_context = self.tx_context
            .remove(&event_data.tx_hash)
            .with_context(|| format!("No context for transaction with hash {}", event_data.tx_hash))?;
        let associated_direct_mint = tx_context
            .direct_mints
            .remove(&DirectPositionKey {
                liquidity,
                amount_0,
                amount_1
            })
            .context("No direct mint associated with NFT position increase liquidity event")?;
        let owner = tx_context.transfer_tos.get(&token_id);

        let mut position = self
                .db
                .get_or_create_position(
                    self.chain_id,
                    &event_data,
                    associated_direct_mint.pool,
                    token_id,
                    associated_direct_mint.lower_tick,
                    associated_direct_mint.upper_tick,
                    false
                )
                .await
                .with_context(|| format!("Could not get or create NFT position with id {token_id}"))?;

        if let Some(owner) = owner {
            position.owner = *owner;
        }

        position.liquidity = position.liquidity.checked_add(liquidity).with_context(|| {
            format!(
                "Could not add {} liquidity to NFT position with id {}: overflow (was {})",
                liquidity, token_id, position.liquidity
            )
        })?;

        self.db
            .update_position(self.chain_id, &event_data, position)
            .await
            .with_context(|| {
                format!("Could not update NFT position with id {token_id} in the database")
            })?;

        Ok(())
    }

    async fn process_decrease_liquidity(&self, event_data: EventData) -> anyhow::Result<()> {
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

        let mut position = self
            .db
            .get_nft_position_or_throw(self.chain_id, token_id)
            .await
            .with_context(|| {
                format!("Could not find NFT position with id {token_id} in the database")
            })?;

        position.liquidity = position.liquidity.checked_sub(liquidity).with_context(|| {
            format!(
                "Could not remove {} liquidity from NFT position with id {}: underflow (was {})",
                liquidity, token_id, position.liquidity
            )
        })?;

        self.db
            .update_position(self.chain_id, &event_data, position)
            .await
            .with_context(|| {
                format!("Could not update NFT position with id {token_id} in the database")
            })?;

        Ok(())
    }
    
    async fn process_mint(&mut self, event_data: EventData) -> anyhow::Result<()> {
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

        let mut pool = self.db.get_pool_or_throw(self.chain_id, pool_address).await.with_context(|| format!("Could not find pool with id {pool_address} in the database"))?;

        pool.token_0.tvl = pool.token_0.tvl.checked_add(amount_0).with_context(|| {
            format!(
                "Could not add {} TVL to token 0 to pool with id {}: overflow (was {})",
                amount_0, pool.id, pool.token_0.tvl
            )
        })?;
        pool.token_1.tvl = pool.token_1.tvl.checked_add(amount_1).with_context(|| {
            format!(
                "Could not add {} TVL to token 1 to pool with id {}: overflow (was {})",
                amount_1, pool.id, pool.token_1.tvl
            )
        })?;

        if lower_tick_idx <= pool.tick && upper_tick_idx > pool.tick {
            pool.liquidity = pool.liquidity.checked_add(liquidity).with_context(|| {
                format!(
                    "Could not add {} liquidity to pool with id {}: overflow (was {})",
                    liquidity, pool.id, pool.liquidity
                )
            })?;
        }

        self.db
            .update_pool(self.chain_id, &event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with id {pool_address} on mint"))?;

        let liquidity_i256: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity {liquidity} to I256"))?;

        let mut lower_tick = self.db
            .get_or_create_tick(
                self.chain_id,
                &event_data,
                pool_address,
                lower_tick_idx,
            )
            .await?;
        lower_tick.liquidity_gross = lower_tick
            .liquidity_gross
            .checked_add(liquidity)
            .with_context(|| format!(
                "Could not add {} liquidity gross to tick {} on pool with id {}: overflow (was {})",
                liquidity, lower_tick_idx, pool_address, lower_tick.liquidity_gross
            ))?;
        lower_tick.liquidity_net = lower_tick
            .liquidity_net
            .checked_add(liquidity_i256)
            .with_context(|| format!(
                "Could not add {} liquidity net to tick {} on pool with id {}: overflow (was {})",
                liquidity, lower_tick_idx, pool_address, lower_tick.liquidity_net
            ))?;
        self.db
            .update_tick(
                self.chain_id,
                &event_data,
                pool_address,
                lower_tick
            )
            .await.with_context(|| format!(
                "Could not update lower tick {lower_tick_idx} on pool with id {pool_address} in the database"
            ))?;
                
        let mut upper_tick = self.db
            .get_or_create_tick(
                self.chain_id,
                &event_data,
                pool_address,
                upper_tick_idx,
            )
            .await?;
        upper_tick.liquidity_gross = upper_tick
            .liquidity_gross
            .checked_add(liquidity)
            .with_context(|| format!(
                "Could not add {} liquidity gross to tick {} on pool with id {}: overflow (was {})",
                liquidity, upper_tick_idx, pool_address, upper_tick.liquidity_gross
            ))?;
        upper_tick.liquidity_net = upper_tick
            .liquidity_net
            .checked_sub(liquidity_i256)
            .with_context( || format!(
                "Could not subtract {} liquidity net to tick {} on pool with id {}: underflow (was {})",
                liquidity, upper_tick_idx, pool_address, upper_tick.liquidity_net
            ))?;
        self.db
            .update_tick(
                self.chain_id,
                &event_data,
                pool_address,
                upper_tick
            )
            .await
            .with_context(|| format!(
                "Could not update upper tick {upper_tick_idx} on pool with id {pool_address} in the database"
            ))?;

        let position_id = get_direct_position_id(owner, lower_tick_idx, upper_tick_idx);

        self.tx_context
            .entry(event_data.tx_hash.clone())
            .or_default()
            .direct_mints
            .insert(
                DirectPositionKey {
                    liquidity,
                    amount_0,
                    amount_1
                },
                DirectPositionMetadata {
                    pool: pool_address,
                    event_data,
                    id: position_id,
                    lower_tick: lower_tick_idx,
                    upper_tick: upper_tick_idx
                }
            );

        Ok(())
    }
    
    async fn process_burn(&mut self, event_data: EventData) -> anyhow::Result<()> {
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

        let mut pool = self.db.get_pool_or_throw(self.chain_id, pool_address).await.with_context(|| format!("Could not find pool with id {pool_address} in the database"))?;

        pool.token_0.tvl = pool.token_0.tvl.checked_sub(amount_0).with_context(|| {
            format!(
                "Could not subtract {} TVL to token 0 to pool with id {}: underflow (was {})",
                amount_0, pool.id, pool.token_0.tvl
            )
        })?;
        pool.token_1.tvl = pool.token_1.tvl.checked_sub(amount_1).with_context(|| {
            format!(
                "Could not subtract {} TVL to token 1 to pool with id {}: underflow (was {})",
                amount_1, pool.id, pool.token_1.tvl
            )
        })?;

        if lower_tick_idx <= pool.tick && upper_tick_idx > pool.tick {
            pool.liquidity = pool.liquidity.checked_sub(liquidity).with_context(|| {
                format!(
                    "Could not subtract {} liquidity to pool with id {}: underflow (was {})",
                    liquidity, pool.id, pool.liquidity
                )
            })?;
        }

        self.db
            .update_pool(self.chain_id, &event_data, pool)
            .await
            .with_context(|| format!("Could not update pool with id {pool_address} on burn"))?;

        let liquidity_i256: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert liquidity {liquidity} to I256"))?;

        let mut lower_tick = self.db
            .get_or_create_tick(
                self.chain_id,
                &event_data,
                pool_address,
                lower_tick_idx,
            )
            .await?;
        lower_tick.liquidity_gross = lower_tick
            .liquidity_gross
            .checked_sub(liquidity)
            .with_context(|| format!(
                "Could not subtract {} liquidity gross to tick {} on pool with id {}: underflow (was {})",
                liquidity, lower_tick_idx, pool_address, lower_tick.liquidity_gross
            ))?;
        lower_tick.liquidity_net = lower_tick
            .liquidity_net
            .checked_sub(liquidity_i256)
            .with_context(|| format!(
                "Could not subtract {} liquidity net to tick {} on pool with id {}: underflow (was {})",
                liquidity, lower_tick_idx, pool_address, lower_tick.liquidity_net
            ))?;
        self.db
            .update_tick(
                self.chain_id,
                &event_data,
                pool_address,
                lower_tick
            )
            .await.with_context(|| format!(
                "Could not update lower tick {lower_tick_idx} on pool with id {pool_address} in the database"
            ))?;
                
        let mut upper_tick = self.db
            .get_or_create_tick(
                self.chain_id,
                &event_data,
                pool_address,
                upper_tick_idx,
            )
            .await?;
        upper_tick.liquidity_gross = upper_tick
            .liquidity_gross
            .checked_sub(liquidity)
            .with_context(|| format!(
                "Could not subtract {} liquidity gross to tick {} on pool with id {}: underflow (was {})",
                liquidity, upper_tick_idx, pool_address, upper_tick.liquidity_gross
            ))?;
        upper_tick.liquidity_net = upper_tick
            .liquidity_net
            .checked_add(liquidity_i256)
            .with_context( || format!(
                "Could not add {} liquidity net to tick {} on pool with id {}: overflow (was {})",
                liquidity, upper_tick_idx, pool_address, upper_tick.liquidity_net
            ))?;
        self.db
            .update_tick(
                self.chain_id,
                &event_data,
                pool_address,
                upper_tick
            )
            .await
            .with_context(|| format!(
                "Could not update upper tick {upper_tick_idx} on pool with id {pool_address} in the database"
            ))?;

        if owner == self.nft_position_manager_address {
            return Ok(())
        }

        let position_id = get_direct_position_id(owner, lower_tick_idx, upper_tick_idx);

        let mut position = self.db
            .get_direct_position_or_throw(
                self.chain_id,
                pool_address,
                position_id
            )
            .await
            .with_context(|| format!(
                "Could not find position with id {position_id} on pool with id {pool_address}")
            )?;

        position.liquidity = position.liquidity.checked_sub(liquidity).with_context(|| {
            format!(
                "Could not remove {} liquidity from NFT position with id {}: underflow (was {})",
                liquidity, position_id, position.liquidity
            )
        })?;

        self.db
            .update_position(self.chain_id, &event_data, position)
            .await
            .with_context(|| {
                format!("Could not update NFT position with id {position_id} in the database")
            })?;

        Ok(())
    }
    
    async fn process_swap(&mut self, event_data: EventData) -> anyhow::Result<()> {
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

        let mut pool = self.db.get_pool_or_throw(self.chain_id, pool_address).await.with_context(|| format!("Could not find pool with id {pool_address} in the database"))?;

        let adjusted_amount_0 = fee_adjusted_amount(amount_0, pool.fee);
        let adjusted_amount_1 = fee_adjusted_amount(amount_1, pool.fee);

        if amount_0.is_positive() {
            let adjusted_amount_0: U256 = adjusted_amount_0.try_into().unwrap();
            let adjusted_amount_1: U256 = (-adjusted_amount_1).try_into().unwrap();

            pool.token_0.tvl = pool.token_0.tvl.checked_add(adjusted_amount_0).with_context(|| {
                format!(
                    "Could not add {} TVL to token 0 to pool with id {}: overflow (was {})",
                    amount_0, pool.id, pool.token_0.tvl
                )
            })?;
            pool.token_1.tvl = pool.token_1.tvl.checked_sub(adjusted_amount_1).with_context(|| {
                format!(
                    "Could not subtract {} TVL to token 1 to pool with id {}: underflow (was {})",
                    amount_1, pool.id, pool.token_1.tvl
                )
            })?;
        } else {
            let adjusted_amount_0: U256 = (-adjusted_amount_0).try_into().unwrap();
            let adjusted_amount_1: U256 = adjusted_amount_1.try_into().unwrap();

            pool.token_0.tvl = pool.token_0.tvl.checked_sub(adjusted_amount_0).with_context(|| {
                format!(
                    "Could not subtract {} TVL to token 0 to pool with id {}: underflow (was {})",
                    amount_0, pool.id, pool.token_0.tvl
                )
            })?;
            pool.token_1.tvl = pool.token_1.tvl.checked_add(adjusted_amount_1).with_context(|| {
                format!(
                    "Could not add {} TVL to token 1 to pool with id {}: overflow (was {})",
                    amount_1, pool.id, pool.token_1.tvl
                )
            })?;
        }

        pool.liquidity = liquidity;
        pool.tick = tick;
        pool.sqrt_price_x96 = sqrt_price_x96;

        self.db
            .update_pool(self.chain_id, &event_data, pool)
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
            .transfer_tos
            .insert(token_id, to);

        Ok(())
    }
}
