use alloy::{dyn_abi::DynSolValue, primitives::B256};
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

pub fn decode_rebalance(event: &ProcessableEvent) -> anyhow::Result<(Address, B256, B256)> {
    let DynSolValue::Tuple(fields) = event
        .data
        .first()
        .context("Rebalance event carries no params tuple")?
    else {
        anyhow::bail!("Rebalance params argument is not a tuple");
    };

    let pool = fields
        .first()
        .context("Rebalance params tuple is missing the pool field")?
        .as_address()
        .context("Rebalance pool field is not an address")?;

    let before_id: B256 = fields
        .get(5)
        .context("Rebalance params tuple is missing the ammPositionIdBefore field")?
        .as_uint()
        .context("Rebalance ammPositionIdBefore field is not a uint")?
        .0
        .into();

    let after_id: B256 = fields
        .get(6)
        .context("Rebalance params tuple is missing the ammPositionIdAfter field")?
        .as_uint()
        .context("Rebalance ammPositionIdAfter field is not a uint")?
        .0
        .into();

    Ok((pool.0.into(), before_id, after_id))
}

impl EventsProcessor {
    pub async fn handle_rebalance(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let (pool, before_id, after_id) =
            decode_rebalance(event).context("Could not decode Rebalance event")?;

        let nft_position_manager = db
            .get_position_nft_position_manager(pool, before_id)
            .await
            .with_context(|| {
                format!(
                    "Could not resolve the NFT position manager of ALM rebalance before-position {before_id}"
                )
            })?;

        let Some(nft_position_manager) = nft_position_manager else {
            tracing::warn!(
                "ALM rebalance on pool {pool} could not inherit strategy link: before-position {before_id} is missing, leaving after-position {after_id} unlinked"
            );
            return Ok(());
        };

        let inherited = db
            .get_nft_position(&mut self.cache, nft_position_manager, before_id)
            .await
            .with_context(|| {
                format!("Could not fetch ALM rebalance before-position with id {before_id}")
            })?
            .and_then(|position| position.tokenized_vault_id());

        let Some(wrapper) = inherited else {
            tracing::warn!(
                "ALM rebalance on pool {pool} could not inherit strategy link: before-position {before_id} is unlinked, leaving after-position {after_id} unlinked"
            );
            return Ok(());
        };

        db.set_nft_position_tokenized_vault_id(
            &mut self.cache,
            nft_position_manager,
            after_id,
            Some(wrapper),
        )
        .await
        .with_context(|| {
            format!("Could not link ALM rebalance after-position {after_id} to wrapper {wrapper}")
        })?;

        Ok(())
    }
}
