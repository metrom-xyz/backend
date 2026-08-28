use alloy::{dyn_abi::DynSolValue, primitives::I256};
use anyhow::Context;
use metrom_commons::types::address::Address;
use metrom_hypersync_indexer_sdk::traits::ProcessableEvent;

use crate::{batch_db::BatchDb, processor::EventsProcessor};

pub struct StrategyPosition {
    lower_tick: i32,
    upper_tick: i32,
    liquidity: I256,
}

pub fn decode_strategy_created(
    event: &ProcessableEvent,
) -> anyhow::Result<(Address, Vec<StrategyPosition>, Address)> {
    let DynSolValue::Tuple(fields) = event
        .data
        .first()
        .context("StrategyCreated event carries no params tuple")?
    else {
        anyhow::bail!("StrategyCreated params argument is not a tuple");
    };

    let pool = fields
        .first()
        .context("StrategyCreated params tuple is missing the pool field")?
        .as_address()
        .context("StrategyCreated pool field is not an address")?;

    let DynSolValue::Array(amm_positions) = fields
        .get(1)
        .context("StrategyCreated params tuple is missing the ammPosition field")?
    else {
        anyhow::bail!("StrategyCreated ammPosition field is not an array");
    };

    let mut positions = Vec::with_capacity(amm_positions.len());
    for entry in amm_positions {
        let DynSolValue::Tuple(position_fields) = entry else {
            anyhow::bail!("StrategyCreated ammPosition entry is not a tuple");
        };

        let (lower_tick, _) = position_fields
            .get(3)
            .context("StrategyCreated ammPosition entry is missing the tickLower field")?
            .as_int()
            .context("StrategyCreated ammPosition tickLower field is not an int")?;
        let lower_tick: i32 = lower_tick
            .try_into()
            .with_context(|| format!("Could not convert ammPosition tickLower {lower_tick} to i32"))?;

        let (upper_tick, _) = position_fields
            .get(4)
            .context("StrategyCreated ammPosition entry is missing the tickUpper field")?
            .as_int()
            .context("StrategyCreated ammPosition tickUpper field is not an int")?;
        let upper_tick: i32 = upper_tick
            .try_into()
            .with_context(|| format!("Could not convert ammPosition tickUpper {upper_tick} to i32"))?;

        let (liquidity, _) = position_fields
            .get(5)
            .context("StrategyCreated ammPosition entry is missing the liquidity field")?
            .as_uint()
            .context("StrategyCreated ammPosition liquidity field is not a uint")?;
        let liquidity: I256 = liquidity
            .try_into()
            .with_context(|| format!("Could not convert ammPosition liquidity {liquidity} to I256"))?;

        positions.push(StrategyPosition {
            lower_tick,
            upper_tick,
            liquidity,
        });
    }

    let lp_wrapper = fields
        .get(3)
        .context("StrategyCreated params tuple is missing the lpWrapper field")?
        .as_address()
        .context("StrategyCreated lpWrapper field is not an address")?;

    Ok((pool.0.into(), positions, lp_wrapper.0.into()))
}

impl EventsProcessor {
    pub async fn handle_strategy_created(
        &mut self,
        db: &mut BatchDb,
        event: &ProcessableEvent,
    ) -> anyhow::Result<()> {
        let (pool, strategy_positions, wrapper) =
            decode_strategy_created(event).context("Could not decode StrategyCreated event")?;

        db.create_alm_strategy(&mut self.cache, event, wrapper, pool)
            .await
            .with_context(|| {
                format!("Could not create ALM strategy with wrapper {wrapper} on pool {pool}")
            })?;

        self.cache.add_alm_wrapper(wrapper);
        self.newly_created_alm_wrappers.push(wrapper);

        // createStrategy atomically mints this strategy's CL positions in the same
        // tx as StrategyCreated, and the event declares each position's ticks and
        // liquidity; match those against this tx's NFPM mints (same as the direct
        // mint matcher) so only the strategy's own positions inherit its wrapper.
        for strategy_position in strategy_positions {
            let matched = self.tx_context.minted_positions.iter().position(|minted| {
                minted.lower_tick == strategy_position.lower_tick
                    && minted.upper_tick == strategy_position.upper_tick
                    && minted.liquidity == strategy_position.liquidity
            });

            let Some(index) = matched else {
                tracing::warn!(
                    "ALM strategy {wrapper} on pool {pool} declares a position (ticks [{}, {}], liquidity {}) with no matching NFPM mint in the same tx; leaving it unlinked",
                    strategy_position.lower_tick,
                    strategy_position.upper_tick,
                    strategy_position.liquidity
                );
                continue;
            };

            let minted = self.tx_context.minted_positions.remove(index);
            db.set_nft_position_tokenized_vault_id(
                &mut self.cache,
                minted.nft_position_manager,
                minted.token_id,
                Some(wrapper),
            )
            .await
                .with_context(|| {
                    format!(
                        "Could not link minted position {} to strategy wrapper {wrapper}",
                        minted.token_id
                    )
                })?;
        }

        Ok(())
    }
}
