use alloy::primitives::{B256, Bytes};
use anyhow::Context;
use metrom_aptos_indexer_sdk::utils::get_event_address;
use metrom_commons::types::serde::{SerdeB256, SerdeBytes};
use serde::Deserialize;
use tracing::Instrument;

use crate::events::EventHandlerContext;

#[derive(Deserialize)]
struct DistributeRewardEventData {
    campaign_id: SerdeB256,
    root: SerdeB256,
    data_hash: SerdeBytes,
}

pub async fn handle_distribute_reward<'a>(context: EventHandlerContext<'a>) -> anyhow::Result<()> {
    tracing::info!("Processing distribute reward event");

    let event_data: DistributeRewardEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for distribute reward campaign event")?;

    let metrom_address = get_event_address(context.event)?;

    context
        .db
        .insert_distribute_reward_event(
            context.chain_id,
            context.transaction,
            context.event_index,
            metrom_address,
            event_data.campaign_id.0,
            event_data.root.0,
            bytes_to_b256(event_data.data_hash.0.clone()).with_context(|| {
                format!("Could not convert bytes {} to B256", event_data.data_hash.0)
            })?,
        )
        .in_current_span()
        .await
        .context("Could not insert distribute reward event entity in the database")?;

    tracing::info!("Distribute reward event successfully processed");

    Ok(())
}

fn bytes_to_b256(value: Bytes) -> anyhow::Result<B256> {
    if value.len() > 32 {
        anyhow::bail!("The passed value is longer than 32 bytes");
    }

    let mut buffer = [0u8; 32];
    let src = value.as_ref();
    buffer[32 - src.len()..].copy_from_slice(src);
    Ok(buffer.into())
}

#[cfg(test)]
mod test {
    use super::*;

    use alloy::primitives::{b256, bytes};

    #[test]
    fn test_bytes_to_b256() {
        assert_eq!(
            bytes_to_b256(bytes!("0x00")).unwrap(),
            b256!("0x0000000000000000000000000000000000000000000000000000000000000000"),
        );
    }

    #[test]
    fn test_bytes_to_b256_greater_than_32() {
        assert!(
            bytes_to_b256(bytes!("0x000000000000000000000000000000000000000000000000000000000000000000000000000000000000")).is_err()
        );
    }
}
