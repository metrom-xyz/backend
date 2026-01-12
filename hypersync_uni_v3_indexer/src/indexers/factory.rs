use alloy::{hex::ToHexExt, primitives::U256};
use anyhow::Context;
use hypersync_client::{
    Decoder,
    net_types::{BlockField, LogField, LogFilter, Query},
};
use metrom_commons::types::address::Address;

use crate::{db::AtomicDb, utils::EventData};

const POOL_CREATED_TOPIC0: &str =
    "0x783cca1c0412dd0d695e784568c96da2e9c22ff989357a2e8b1d9b2b4e6b7118";

pub struct FactoryIndexer {
    hypersync_client: hypersync_client::Client,
    factory_address: String,
    decoder: Decoder,
}

impl FactoryIndexer {
    pub fn new(hypersync_client: hypersync_client::Client, factory_address: Address) -> Self {
        Self {
            hypersync_client,
            factory_address: factory_address.encode_hex_with_prefix(),
            decoder: Decoder::from_signatures(&[
                "PoolCreated(address indexed token0, address indexed token1, uint24 indexed fee, int24 tickSpacing, address pool)",
            ])
            .unwrap()
        }
    }

    pub async fn index(
        &self,
        db: &mut AtomicDb,
        mut from_block: u64,
        to_block: u64,
    ) -> anyhow::Result<()> {
        while from_block < to_block {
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

            for event in events.data {
                let event_data =
                    EventData::new(&self.decoder, event).context("Could not decode event data")?;

                let token_0: Address = event_data
                    .indexed
                    .get(0)
                    .context("No 0 index entry in indexed topics for pool created event")?
                    .as_address()
                    .context("Could not parse token 0 address in pool created event")?
                    .0
                    .into();

                let token_1: Address = event_data
                    .indexed
                    .get(1)
                    .context("No 1 index entry in indexed topics for pool created event")?
                    .as_address()
                    .context("Could not parse token 1 address in pool created event")?
                    .0
                    .into();

                let fee: U256 = event_data
                    .indexed
                    .get(2)
                    .context("No 2 index entry in indexed topics for pool created event")?
                    .as_uint()
                    .context("Could not convert fee to unsigned int in pool created event")?
                    .0;
                let fee: i32 = fee
                    .try_into()
                    .with_context(|| format!("Could not convert fee {fee} to i32"))?;

                let address: Address = event_data
                    .body
                    .get(1)
                    .context("No 1 index entry in body topics for pool created event")?
                    .as_address()
                    .context("Could not parse address in pool created event")?
                    .0
                    .into();

                db.insert_pool(&event_data, address, token_0, token_1, fee, 0, U256::ZERO)
                    .await
                    .with_context(|| format!("Could not insert pool with address {address}"))?;

                tracing::debug!(
                    "Pool created event successfully processed for pool {} at timestamp {}",
                    address,
                    event_data.timestamp
                );
            }

            tracing::info!(
                "{} events processed for factory in block range {} to {}",
                events_amount,
                from_block,
                events.next_block - 1
            );

            from_block = events.next_block;
        }

        Ok(())
    }
}
