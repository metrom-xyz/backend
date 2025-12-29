use std::{collections::HashMap, sync::Arc};

use alloy::primitives::{I256, U256};
use anyhow::Context;
use hypersync_client::{
    Client, Decoder,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use crate::{db::Db, indexers::factory::IndexedPool};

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

pub struct PoolAndNftPositionManagerIndexer {
    chain_id: i32,
    client: Arc<Client>,
    chain_adapter_client: Arc<ChainAdapterClient>,
    db: Arc<Db>,
    nft_position_manager_address: String,
    pool_addresses: Vec<Address>,
    decoder: Decoder,
}

impl PoolAndNftPositionManagerIndexer {
    pub fn new(
        chain_id: i32,
        client: Arc<Client>,
        chain_adapter_client: Arc<ChainAdapterClient>,
        db: Arc<Db>,
        nft_position_manager_address: String,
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
            .unwrap()
        }
    }

    pub fn extend_pool_addresses(&mut self, new_pool_addresses: Vec<Address>) {
        self.pool_addresses.extend(new_pool_addresses);
    }

    pub async fn index(
        &self,
        from_block: u64,
        to_block: u64,
        mut indexed_pools: HashMap<Address, IndexedPool>,
    ) -> anyhow::Result<()> {
        let mut filtered_addresses: Vec<String> = vec![];
        for address in &self.pool_addresses {
            filtered_addresses.push(address.to_string());
        }
        filtered_addresses.push(self.nft_position_manager_address.to_string());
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
                LogField::Address,
                LogField::Topic0,
                LogField::Topic1,
                LogField::Topic2,
                LogField::Topic3,
                LogField::Data,
            ])
            .select_block_fields([BlockField::Number]);

        let events = self.client.get_events(query).await.unwrap();

        for event in events.data {
            if let Ok(decoded_log) = self.decoder.decode_log(&event.log) {
                let decoded_log = decoded_log.context("Could not decode event")?;

                match decoded_log.selector.unwrap().to_string().as_str() {
                    INITIALIZED_TOPIC0 => {
                        let block_number =
                            event.log.block_number.unwrap().checked_mul(1u64).unwrap();
                        let address: Address = event.log.address.unwrap().try_into().unwrap();
                        let indexed_pool = indexed_pools.remove(&address).unwrap();

                        let sqrt_price_x96: U256 = decoded_log.body[0].as_uint().unwrap().0;
                        let tick: I256 = decoded_log.body[1].as_int().unwrap().0;
                        let tick: i32 = tick.try_into().with_context(|| {
                            format!("Could not convert tick value {tick} to i32")
                        })?;

                        self.db
                            .insert_pool(
                                self.chain_id,
                                block_number,
                                self.chain_adapter_client.clone(),
                                address,
                                indexed_pool.token_0,
                                indexed_pool.token_1,
                                indexed_pool.fee,
                                tick,
                                sqrt_price_x96,
                            )
                            .await
                            .with_context(|| {
                                format!("Could not insert pool with address {address}")
                            })?;

                        tracing::info!("Inserted pool with address {address}");
                    }
                    INCREASE_LIQUIDITY_TOPIC0 => {
                        println!("Increase liquidity event detected");
                    }
                    DECREASE_LIQUIDITY_TOPIC0 => {
                        println!("Decrease liquidity event detected");
                    }
                    MINT_TOPIC0 => {
                        println!("Mint event detected");
                    }
                    BURN_TOPIC0 => {
                        println!("Burn event detected");
                    }
                    SWAP_TOPIC0 => {
                        println!("Swap event detected");
                    }
                    TRANSFER_TOPIC0 => {
                        println!("Transfer event detected");
                    }
                    other => {
                        tracing::warn!("Unhandled event with topic0 {other} detected");
                    }
                }
            }
        }

        Ok(())
    }
}
