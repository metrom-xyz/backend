use std::collections::HashMap;

use alloy::primitives::{B256, I256};
use anyhow::Context;
use hypersync_client::{
    Decoder,
    format::FixedSizeData,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use metrom_commons::types::address::Address;

use crate::utils::{EventData, fee_adjusted_amount, get_direct_position_id};

pub struct PoolAndNftPositionManagerIndexer {
    hypersync_client: hypersync_client::Client,
    nft_position_manager_address: Address,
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

    async fn process_transfer(&mut self, event_data: EventData) -> anyhow::Result<()> {
        
    }
}
