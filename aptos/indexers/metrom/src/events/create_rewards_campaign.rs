use alloy::primitives::{B256, U64};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::address::Address;
use serde::Deserialize;

use crate::{
    db::campaigns::{Reward, RewardsCampaign},
    events::EventHandlerContext,
};

#[derive(Deserialize)]
struct CreateRewardsCampaignEventData<'a> {
    id: B256,
    owner: Address,
    from: NaiveDateTime,
    to: NaiveDateTime,
    kind: u32,
    data: &'a [u8],
    specification_hash: Option<B256>,
    reward_tokens: Vec<Address>,
    reward_amounts: Vec<U64>,
    reward_fees: Vec<U64>,
}

pub async fn handle_create_rewards_campaign<'a>(
    context: EventHandlerContext<'a>,
) -> anyhow::Result<()> {
    let event_data: CreateRewardsCampaignEventData = serde_json::from_str(&context.event.data)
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
            metrom_address,
            context.transaction.version,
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
                from: event_data.from,
                to: event_data.to,
                kind: event_data.kind as i32,
                data: event_data.data,
                specification_hash: event_data.specification_hash,
                rewards,
            },
        )
        .await
        .context("Could not insert rewards campaign entity in the database")?;

    tracing::info!("Create rewards campaign event successfully processed");

    Ok(())
}
