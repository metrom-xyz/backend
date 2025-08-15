use alloy::primitives::{B256, U64, U256};
use anyhow::Context;
use chrono::DateTime;
use metrom_commons::{types::address::Address, utils::u256_to_naive_date_time};
use serde::Deserialize;
use tracing::Instrument;

use crate::{
    db::campaigns::{Reward, RewardsCampaign},
    events::EventHandlerContext,
    types::Optional32Bytes,
};

#[derive(Deserialize)]
struct CreateRewardsCampaignEventData<'a> {
    id: B256,
    owner: Address,
    from: U256,
    to: U256,
    kind: u32,
    data: &'a [u8],
    specification_hash: Optional32Bytes,
    reward_tokens: Vec<Address>,
    reward_amounts: Vec<U64>,
    reward_fees: Vec<U64>,
}

pub async fn handle_create_rewards_campaign<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    tracing::info!("Processing create rewards campaign event");

    let mut event_data: CreateRewardsCampaignEventData = serde_json::from_str(&context.event.data)
        .context("Could not deserialize data for create rewards campaign event")?;

    let metrom_address = context.metrom_address()?;

    let mut rewards = vec![];
    let mut reward_amounts_iter = event_data.reward_amounts.into_iter();
    let mut reward_fees_iter = event_data.reward_fees.into_iter();
    for token in event_data.reward_tokens.into_iter() {
        rewards.push(Reward {
            token,
            amount: reward_amounts_iter
                .next()
                .context("Inconsistent array lengths")?,
            fee: reward_fees_iter
                .next()
                .context("Inconsistent array lengths")?,
        });
    }

    context
        .db
        .insert_rewards_campaign(
            context.chain_id,
            context.chain_adapter_client,
            metrom_address,
            context.transaction,
            context.event_index,
            RewardsCampaign {
                id: event_data.id,
                creation_timestamp: DateTime::from_timestamp(
                    context
                        .transaction
                        .timestamp
                        .context("No timestamp in transaction")?
                        .seconds,
                    0,
                )
                .context("Could not build transaction timestamp")?
                .naive_utc(),
                creation_block_number: context.transaction.block_height,
                owner: event_data.owner,
                from: u256_to_naive_date_time(event_data.from)?,
                to: u256_to_naive_date_time(event_data.to)?,
                kind: event_data.kind as i32,
                data: event_data.data,
                specification_hash: event_data.specification_hash.vec.pop(),
                rewards,
            },
        )
        .in_current_span()
        .await
        .context("Could not insert rewards campaign entity in the database")?;

    tracing::info!("Create rewards campaign event successfully processed");

    Ok(())
}
