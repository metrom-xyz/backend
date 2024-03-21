use std::sync::Arc;

use anyhow::Context;
use bigdecimal::{BigDecimal, ToPrimitive};
use diesel::{insert_into, prelude::*, update};
use diesel_async::{pg::AsyncPgConnection, pooled_connection::deadpool::Object, RunQueryDsl};
use futures::StreamExt;

use crate::{
    db::{
        models::Checkpoint,
        schema::{campaigns, checkpoints},
    },
    subgraph::{blocks_client::BlocksSubgraphClient, metrom_client::MetromSubgraphClient},
};

pub async fn index(
    mut db_connection: Object<AsyncPgConnection>,
    chain_id: u32,
    reorg_offset: u8,
    blocks_subgraph_client: Arc<BlocksSubgraphClient>,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> anyhow::Result<usize> {
    let from_block =
        get_checkpoint_block(&mut db_connection, chain_id, metrom_subgraph_client.clone()).await?;

    let latest_valid_block = blocks_subgraph_client
        .fetch_latest_block_number(reorg_offset)
        .await
        .context("Could not fetch latest block number with reorg offset")?;

    let mut stream = metrom_subgraph_client
        .stream_new_campaigns_in_blocks_range(from_block, latest_valid_block)
        .context("Could not get new campaigns in block range stream")?;

    let mut inserted = 0usize;
    while let Some(campaign) = stream.next().await {
        let campaign = match campaign {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    "Error while streaming new campaigns from block {} to {}: {:?}",
                    from_block,
                    latest_valid_block,
                    err
                );
                continue;
            }
        };

        inserted += match insert_into(campaigns::table)
            .values(&campaign)
            .on_conflict_do_nothing()
            .execute(&mut db_connection)
            .await
        {
            Ok(res) => res,
            Err(err) => {
                tracing::error!(
                    "Could not insert new campaign at address 0x{:x} into the database: {:?}",
                    campaign.address.0,
                    err
                );
                continue;
            }
        };
    }

    let chain_id: BigDecimal = chain_id.into();
    let latest_valid_block: BigDecimal = latest_valid_block.into();
    update(checkpoints::table)
        .filter(checkpoints::dsl::chain_id.eq(chain_id))
        .set(checkpoints::dsl::block_number.eq(latest_valid_block.clone()))
        .execute(&mut db_connection)
        .await
        .context("Could not update chain checkpoint")?;

    tracing::info!(
        "{} new campaign(s) indexed from block {} to {}",
        inserted,
        from_block,
        latest_valid_block
    );

    Ok(inserted)
}

async fn get_checkpoint_block(
    db_connection: &mut AsyncPgConnection,
    chain_id: u32,
    metrom_subgraph_client: Arc<MetromSubgraphClient>,
) -> anyhow::Result<u64> {
    let chain_id_bd: BigDecimal = chain_id.into();

    if let Some(checkpoint) = checkpoints::table
        .find(chain_id_bd)
        .first::<Checkpoint>(db_connection)
        .await
        .optional()
        .context(format!(
            "Could not fetch checkpoint for chain with id {chain_id}"
        ))?
    {
        let block_number = checkpoint.block_number;
        if let Some(block_number) = block_number.to_u64() {
            Ok(block_number)
        } else {
            Err(anyhow::anyhow!("Could not convert {block_number} to u64"))
        }
    } else {
        metrom_subgraph_client
            .fetch_factory_deployment_block_number()
            .await
    }
}
