use alloy::primitives::U256;
use anyhow::Context;
use metrom_commons::{
    constants::U256_1_000_000,
    types::{
        campaign_target::AmmPoolLiquidityTarget, positions::ConcentratedAmmPoolLiquidityPosition,
    },
};
use metrom_data_sources::{
    encode_carbon_order_id,
    traits::{Update, amm::carbon_liquidity::CarbonAmmPoolUpdateEvent},
};

use crate::{
    tasks::campaigns::process::{
        ProcessedWhitelistAndBlacklist, distributor::Distributor, enforce_data_source_ready,
        process_whitelist_and_blacklist,
    },
    types::campaigns::{
        CampaignProcessor, ProcessCampaignContext, ProcessedBundle, UpdatesProcessor,
    },
};

use super::process_kpi;

impl
    UpdatesProcessor<
        AmmPoolLiquidityTarget,
        3,
        ConcentratedAmmPoolLiquidityPosition,
        CarbonAmmPoolUpdateEvent,
    > for Distributor<AmmPoolLiquidityTarget, 3, ConcentratedAmmPoolLiquidityPosition>
{
    fn process(&mut self, update: Update<CarbonAmmPoolUpdateEvent>) -> anyhow::Result<()> {
        self.distribute(update.timestamp)?;

        let positions = self.positions();

        match update.event {
            CarbonAmmPoolUpdateEvent::StrategyChange {
                id,
                owner,
                order0,
                order1,
            } => {
                let order0_id = encode_carbon_order_id(id.clone(), 0);
                let liquidity0 = if order0.active {
                    order0.liquidity
                } else {
                    U256::ZERO
                };
                match positions.base_position_by_id(&order0_id) {
                    Some(position) => {
                        position.owner = owner;
                        position.lower_tick = order0.lower_tick;
                        position.upper_tick = order0.upper_tick;
                        position.liquidity = liquidity0;
                    }
                    None => {
                        positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                            id: order0_id,
                            owner,
                            lower_tick: order0.lower_tick,
                            upper_tick: order0.upper_tick,
                            liquidity: liquidity0,
                            tokenized_vault_id: None,
                        });
                    }
                };

                let order1_id = encode_carbon_order_id(id.clone(), 1);
                let liquidity1 = if order1.active {
                    order1.liquidity
                } else {
                    U256::ZERO
                };
                match positions.base_position_by_id(&order1_id) {
                    Some(position) => {
                        position.owner = owner;
                        position.lower_tick = order1.lower_tick;
                        position.upper_tick = order1.upper_tick;
                        position.liquidity = liquidity1;
                    }
                    None => {
                        positions.insert_base_position(ConcentratedAmmPoolLiquidityPosition {
                            id: order1_id,
                            owner,
                            lower_tick: order1.lower_tick,
                            upper_tick: order1.upper_tick,
                            liquidity: liquidity1,
                            tokenized_vault_id: None,
                        });
                    }
                };
            }
            CarbonAmmPoolUpdateEvent::StrategyTransfer { id, to } => {
                // here we don't throw if we don't find the orders as they might have been blacklisted
                // for example

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 0))
                {
                    position.owner = to;
                }

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 1))
                {
                    position.owner = to;
                }
            }
            CarbonAmmPoolUpdateEvent::StrategyDelete(id) => {
                // here we just set liquidity to zero for both the deleted strategy's orders

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 0))
                {
                    position.liquidity = U256::ZERO;
                }

                if let Some(position) =
                    positions.base_position_by_id(&encode_carbon_order_id(id.clone(), 1))
                {
                    position.liquidity = U256::ZERO;
                }
            }
            CarbonAmmPoolUpdateEvent::TickChange(new_tick) => {
                self.target().tick = Some(new_tick);
            }
        };

        Ok(())
    }

    fn finalize(self) -> anyhow::Result<ProcessedBundle> {
        self.finalize()
    }
}

pub struct CarbonAmmPoolLiquidityMarker;

#[async_trait::async_trait]
impl CampaignProcessor<CarbonAmmPoolLiquidityMarker> for AmmPoolLiquidityTarget {
    async fn process(
        mut self,
        _: CarbonAmmPoolLiquidityMarker,
        context: ProcessCampaignContext,
    ) -> anyhow::Result<ProcessedBundle> {
        let ProcessCampaignContext {
            chain_type,
            chain_id,
            db,
            distribution_period,
            mut campaign,
            resolver_client,
            data_sources_registry,
            additional_whitelist,
            additional_blacklist,
        } = context;

        let data_source = data_sources_registry.try_get_carbon_liquidity_processable_dex(chain_type, chain_id, &self.dex).with_context(|| format!("Could not find Carbon liquidity data source for dex {} in chain with type {} and id {}", &self.dex, chain_type, chain_id))?;

        enforce_data_source_ready(data_source, distribution_period.to, "Carbon AMM", &self.dex)
            .await?;

        let positions = if !distribution_period.needs_initialization {
            db.get_campaign_concentrated_amm_pool_liquidity_positions(
                chain_type,
                chain_id,
                campaign.id,
            )
            .await?
        } else {
            tracing::info!("Activating campaign with id {}", campaign.id);

            let campaign_activation_block = resolver_client
                .resolve_block_at(chain_type, chain_id, campaign.from)
                .await?;

            let pool_state = data_source
                .fetch_pool_state_at_block(campaign_activation_block.number, self.pool)
                .await?;
            self.tick = Some(pool_state.tick);
            self.sqrt_price_x96 = Some(pool_state.sqrt_price_x96);

            let positions = data_source
                .fetch_carbon_positions_at_block(campaign_activation_block.number, self.pool)
                .await?;

            campaign.updated_at = Some(campaign.from);

            positions
        };

        let campaign_pool_id = self.pool;

        let processed_kpi = process_kpi(
            db.clone(),
            chain_type,
            chain_id,
            self.pool,
            distribution_period,
            campaign.specification.as_ref(),
        )
        .await?;

        let ProcessedWhitelistAndBlacklist {
            whitelist,
            blacklist,
        } = process_whitelist_and_blacklist(
            campaign.specification.as_ref(),
            additional_whitelist.clone(),
            additional_blacklist.clone(),
        );

        let mut distributor = Distributor::new(
            chain_type,
            campaign,
            self,
            distribution_period,
            // Carbon only supports liquidity weighting
            [U256::ZERO, U256::ZERO, U256_1_000_000],
            positions,
            Some(processed_kpi),
            whitelist,
            blacklist,
        )
        .await?;

        let updates = data_source
            .fetch_carbon_updates_in_range(
                campaign_pool_id,
                distribution_period.from,
                distribution_period.to,
            )
            .await?;

        for update in updates.into_iter() {
            distributor.process(update)?;
        }

        distributor.finalize()
    }
}
