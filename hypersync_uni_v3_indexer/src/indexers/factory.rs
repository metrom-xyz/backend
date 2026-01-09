use std::{collections::HashMap, sync::Arc};

use alloy::primitives::U256;
use anyhow::Context;
use hypersync_client::{
    Client, Decoder,
    net_types::{LogField, LogFilter, Query},
};
use metrom_commons::types::address::Address;

use crate::indexers::IndexerBundle;

const POOL_CREATED_TOPIC0: &str =
    "0x783cca1c0412dd0d695e784568c96da2e9c22ff989357a2e8b1d9b2b4e6b7118";

pub struct IndexedPool {
    pub token_0: Address,
    pub token_1: Address,
    pub fee: U256,
}

pub struct FactoryIndexer {
    client: Arc<Client>,
    factory_address: String,
    decoder: Decoder,
}

impl FactoryIndexer {
    pub fn new(client: Arc<Client>, factory_address: String) -> Self {
        Self {
            client,
            factory_address,
            decoder: Decoder::from_signatures(&[
                "PoolCreated(address indexed token0, address indexed token1, uint24 indexed fee, int24 tickSpacing, address pool)",
            ])
            .unwrap()
        }
    }

    pub async fn index(
        &self,
        from_block: u64,
        to_block: u64,
    ) -> anyhow::Result<IndexerBundle<HashMap<Address, IndexedPool>>> {
        let query = Query::new()
            .from_block(from_block)
            .to_block_excl(to_block)
            .where_logs(
                LogFilter::all()
                    .and_address([self.factory_address.clone()])
                    .unwrap()
                    .and_topic0([POOL_CREATED_TOPIC0])
                    .unwrap(),
            )
            .select_log_fields([
                LogField::Topic0,
                LogField::Topic1,
                LogField::Topic2,
                LogField::Topic3,
                LogField::Data,
            ]);

        let events = self.client.get_events(query).await.unwrap();

        if !events.data.is_empty() {
            tracing::info!(
                "Found {} factory events in range {} to {}",
                events.data.len(),
                from_block,
                to_block
            );
        }

        let mut indexed_pools = HashMap::new();
        for event in events.data {
            let decoded_log = self
                .decoder
                .decode_log(&event.log)
                .context("Could not decode event to PoolCreated structured data")?;
            let decoded_log = decoded_log.unwrap();

            let address: Address = decoded_log.body[1].as_address().unwrap().into();
            let fee = decoded_log.indexed[2].as_uint().unwrap().0;

            indexed_pools.insert(
                address,
                IndexedPool {
                    token_0: decoded_log.indexed[0].as_address().unwrap().into(),
                    token_1: decoded_log.indexed[1].as_address().unwrap().into(),
                    fee: fee
                        .try_into()
                        .with_context(|| format!("Could not convert fee {fee} to i32"))?,
                },
            );
        }

        Ok(IndexerBundle {
            next_block: events.next_block,
            data: indexed_pools,
        })
    }
}
