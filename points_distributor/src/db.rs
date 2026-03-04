use std::collections::HashMap;

use alloy::primitives::{Bytes, U256};
use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use metrom_commons::types::chain_type::ChainType;
use metrom_commons::{
    db::DbConnectError,
    types::{address::Address, amm_pool_id::AmmPoolId},
};
use metrom_data_sources::traits::amm::concentrated_liquidity::{
    ConcentratedLiquidityAmmPool, TokenAddressWithDecimals,
};
use metrom_data_sources::traits::amm::full_range_liquidity::{
    FullRangeLiquidityAmmPool, TokenAddressWithTvl,
};
use metrom_points_commons::SupportedAmm;
use tokio_postgres::types::Type;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    types::{
        campaign::{
            AmmPoolLiquidityTarget, AmmPoolNetSwapVolumeTarget, Campaign, CampaignTarget,
            ChateauTarget, GmxV1Target, LiquityCollateralTarget, OdysseyTarget, PriceRange,
            ProcessedCampaign,
        },
        config::{CampaignConfig, LiquidityLandConfig},
        positions::{
            BasePosition, BasePositions, ConcentratedLiquidityAmmPoolPosition,
            ConcentratedLiquidityAmmPoolPositions, FullRangeLiquidityAmmPoolPosition,
            FullRangeLiquidityAmmPoolPositions, Positions, TokenizedVaultPosition,
        },
    },
    utils::{ConcentratedAmmPoolPositionWeightData, FullRangeAmmPoolPositionWeightData},
};

#[cfg_attr(test, mockall::automock)]
#[async_trait::async_trait]
pub trait Queryable: Send + Sync + 'static {
    async fn store_campaigns(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaigns: Vec<CampaignConfig>,
    ) -> anyhow::Result<u64>;

    async fn store_liquidity_land_configs(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        liquidity_land_configs: HashMap<String, LiquidityLandConfig>,
    ) -> anyhow::Result<u64>;

    async fn get_processable_campaigns(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        update_time: &NaiveDateTime,
    ) -> anyhow::Result<Vec<Campaign>>;

    async fn get_campaign_base_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
    ) -> anyhow::Result<BasePositions>;

    async fn get_campaign_concentrated_liquidity_amm_pool_and_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
    ) -> anyhow::Result<
        Option<(
            ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityAmmPoolPositions,
        )>,
    >;

    async fn get_campaign_full_range_liquidity_amm_pool_and_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
    ) -> anyhow::Result<
        Option<(
            FullRangeLiquidityAmmPool,
            FullRangeLiquidityAmmPoolPositions,
        )>,
    >;

    async fn save_processed_campaign(
        &self,
        processed_campaign: ProcessedCampaign,
    ) -> anyhow::Result<()>;
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            metrom_commons::db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }
}

#[async_trait::async_trait]
impl Queryable for Db {
    async fn store_campaigns(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaigns: Vec<CampaignConfig>,
    ) -> anyhow::Result<u64> {
        struct StoreCampaignsParams {
            brands: Vec<String>,
            targeted_brands: Vec<String>,
            ids: Vec<i32>,
            froms: Vec<NaiveDateTime>,
            tos: Vec<NaiveDateTime>,
            interval_seconds: Vec<i32>,
            multipliers: Vec<f64>,
        }

        struct StoreBaseTargetsParams {
            campaign_ids: Vec<i32>,
            addresses: Vec<Address>,
        }

        struct StoreAmmPoolLiquidityTargetsParams {
            campaign_ids: Vec<i32>,
            amms: Vec<SupportedAmm>,
            dexes: Vec<String>,
            pool_ids: Vec<AmmPoolId>,
            invert_tokens: Vec<bool>,
            weight_target_tokens: Vec<Option<Address>>,
            weight_target_token0s: Vec<Option<bool>>,
            price_range_from: Vec<Option<i32>>,
            price_range_to: Vec<Option<i32>>,
        }

        struct StoreAmmPoolNetSwapVolumeTargetsParams {
            campaign_ids: Vec<i32>,
            pool_ids: Vec<AmmPoolId>,
            token_addresses: Vec<Address>,
            token_decimals: Vec<i32>,
        }

        struct StoreGmxV1TargetsParams {
            campaign_ids: Vec<i32>,
            brands: Vec<String>,
        }

        struct StoreOdysseyTargetsParams {
            campaign_ids: Vec<i32>,
            brands: Vec<String>,
            strategy_ids: Vec<i32>,
            assets: Vec<Address>,
        }

        struct StoreChateauTargetsParams {
            campaign_ids: Vec<i32>,
            brands: Vec<String>,
        }

        struct StoreBlacklistParams {
            campaign_id: i32,
            items: Vec<Address>,
        }

        struct StoreParams {
            campaigns: StoreCampaignsParams,
            liquity_v2_debt_targets: StoreBaseTargetsParams,
            liquity_v2_stability_pool_targets: StoreBaseTargetsParams,
            amm_pool_liquidity_targets: StoreAmmPoolLiquidityTargetsParams,
            amm_pool_net_swap_volume_targets: StoreAmmPoolNetSwapVolumeTargetsParams,
            gmx_v1_targets: StoreGmxV1TargetsParams,
            odyssey_targets: StoreOdysseyTargetsParams,
            chateau_targets: StoreChateauTargetsParams,
            blacklists: Vec<StoreBlacklistParams>,
        }

        let mut params = StoreParams {
            campaigns: StoreCampaignsParams {
                brands: vec![],
                targeted_brands: vec![],
                ids: vec![],
                froms: vec![],
                tos: vec![],
                interval_seconds: vec![],
                multipliers: vec![],
            },
            liquity_v2_debt_targets: StoreBaseTargetsParams {
                campaign_ids: vec![],
                addresses: vec![],
            },
            liquity_v2_stability_pool_targets: StoreBaseTargetsParams {
                campaign_ids: vec![],
                addresses: vec![],
            },
            amm_pool_liquidity_targets: StoreAmmPoolLiquidityTargetsParams {
                campaign_ids: vec![],
                amms: vec![],
                dexes: vec![],
                pool_ids: vec![],
                invert_tokens: vec![],
                weight_target_tokens: vec![],
                weight_target_token0s: vec![],
                price_range_from: vec![],
                price_range_to: vec![],
            },
            amm_pool_net_swap_volume_targets: StoreAmmPoolNetSwapVolumeTargetsParams {
                campaign_ids: vec![],
                pool_ids: vec![],
                token_addresses: vec![],
                token_decimals: vec![],
            },
            gmx_v1_targets: StoreGmxV1TargetsParams {
                campaign_ids: vec![],
                brands: vec![],
            },
            odyssey_targets: StoreOdysseyTargetsParams {
                campaign_ids: vec![],
                brands: vec![],
                strategy_ids: vec![],
                assets: vec![],
            },
            chateau_targets: StoreChateauTargetsParams {
                campaign_ids: vec![],
                brands: vec![],
            },
            blacklists: vec![],
        };

        for campaign in campaigns.into_iter() {
            params.campaigns.brands.push(campaign.brand);
            params
                .campaigns
                .targeted_brands
                .push(campaign.targeted_brand);
            params.campaigns.ids.push(campaign.id);
            params.campaigns.froms.push(
                DateTime::from_timestamp(campaign.from, 0)
                    .unwrap()
                    .naive_utc(),
            );
            params.campaigns.tos.push(
                DateTime::from_timestamp(campaign.to, 0)
                    .unwrap()
                    .naive_utc(),
            );
            params
                .campaigns
                .interval_seconds
                .push(campaign.interval_seconds);
            params.campaigns.multipliers.push(campaign.multiplier);

            if let Some(items) = campaign.blacklist {
                params.blacklists.push(StoreBlacklistParams {
                    campaign_id: campaign.id,
                    items,
                });
            }

            match campaign.target {
                CampaignTarget::LiquityV2Debt(target) => {
                    params
                        .liquity_v2_debt_targets
                        .campaign_ids
                        .push(campaign.id);
                    params
                        .liquity_v2_debt_targets
                        .addresses
                        .push(target.collateral);
                }
                CampaignTarget::LiquityV2StabilityPool(target) => {
                    params
                        .liquity_v2_stability_pool_targets
                        .campaign_ids
                        .push(campaign.id);
                    params
                        .liquity_v2_stability_pool_targets
                        .addresses
                        .push(target.collateral);
                }
                CampaignTarget::AmmPoolLiquidity(target) => {
                    params
                        .amm_pool_liquidity_targets
                        .campaign_ids
                        .push(campaign.id);
                    params.amm_pool_liquidity_targets.amms.push(target.amm);
                    params.amm_pool_liquidity_targets.dexes.push(target.dex);
                    params
                        .amm_pool_liquidity_targets
                        .pool_ids
                        .push(target.pool_id);
                    params
                        .amm_pool_liquidity_targets
                        .invert_tokens
                        .push(target.invert_tokens);
                    params
                        .amm_pool_liquidity_targets
                        .weight_target_tokens
                        .push(target.weight_target_token);
                    params
                        .amm_pool_liquidity_targets
                        .weight_target_token0s
                        .push(target.weight_target_token0);
                    if let Some(range) = target.price_range {
                        params
                            .amm_pool_liquidity_targets
                            .price_range_from
                            .push(Some(range.from));
                        params
                            .amm_pool_liquidity_targets
                            .price_range_to
                            .push(Some(range.to));
                    } else {
                        params
                            .amm_pool_liquidity_targets
                            .price_range_from
                            .push(None);
                        params.amm_pool_liquidity_targets.price_range_to.push(None);
                    };
                }
                CampaignTarget::AmmPoolNetSwapVolume(target) => {
                    params
                        .amm_pool_net_swap_volume_targets
                        .campaign_ids
                        .push(campaign.id);
                    params
                        .amm_pool_net_swap_volume_targets
                        .pool_ids
                        .push(target.pool_id);
                    params
                        .amm_pool_net_swap_volume_targets
                        .token_addresses
                        .push(target.token_address);
                    params
                        .amm_pool_net_swap_volume_targets
                        .token_decimals
                        .push(target.token_decimals);
                }
                CampaignTarget::GmxV1Liquidity(target) => {
                    params.gmx_v1_targets.campaign_ids.push(campaign.id);
                    params.gmx_v1_targets.brands.push(target.brand);
                }
                CampaignTarget::Odyssey(target) => {
                    params.odyssey_targets.campaign_ids.push(campaign.id);
                    params.odyssey_targets.brands.push(target.brand);
                    params.odyssey_targets.strategy_ids.push(target.strategy_id);
                    params.odyssey_targets.assets.push(target.asset);
                }
                CampaignTarget::ChateauNetMint(target) => {
                    params.chateau_targets.campaign_ids.push(campaign.id);
                    params.chateau_targets.brands.push(target.brand);
                }
            }
        }

        let mut client = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?;
        let transaction = client
            .transaction()
            .await
            .context("Could not initialize transaction")?;

        let stored = transaction.execute(
            "INSERT INTO campaigns(chain_type, chain_id, id, brand, targeted_brand, \"from\", \"to\", interval_seconds, multiplier)
            SELECT $1, $2, id, brand, targeted_brand, \"from\", \"to\", interval_seconds, multiplier
            FROM UNNEST($3::INTEGER[], $4::VARCHAR[], $5::VARCHAR[], $6::TIMESTAMP[], $7::TIMESTAMP[], $8::INTEGER[], $9::DOUBLE PRECISION[])
            AS t(id, brand, targeted_brand, \"from\", \"to\", interval_seconds, multiplier)
            ON CONFLICT (chain_type, chain_id, id) DO UPDATE SET targeted_brand = EXCLUDED.targeted_brand",
            &[
                &chain_type,
                &chain_id,
                &params.campaigns.ids,
                &params.campaigns.brands,
                &params.campaigns.targeted_brands,
                &params.campaigns.froms,
                &params.campaigns.tos,
                &params.campaigns.interval_seconds,
                &params.campaigns.multipliers,
            ],
        )
        .await.context("Could not store campaigns")?;

        transaction
            .execute(
                "INSERT INTO liquity_v2_debt_targets(chain_type, chain_id, campaign_id, collateral_address)
                SELECT $1, $2, id, collateral_address
                FROM UNNEST($3::INTEGER[], $4::BYTEA[])
                AS t(id, collateral_address)
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.liquity_v2_debt_targets.campaign_ids,
                    &params.liquity_v2_debt_targets.addresses,
                ],
            )
            .await
            .context("Could not store debt targets")?;

        transaction
            .execute(
                "INSERT INTO liquity_v2_stability_pool_targets(chain_type, chain_id, campaign_id, collateral_address)
                SELECT $1, $2, campaign_id, collateral_address
                FROM UNNEST($3::INTEGER[], $4::BYTEA[])
                AS t(campaign_id, collateral_address)
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.liquity_v2_stability_pool_targets.campaign_ids,
                    &params.liquity_v2_stability_pool_targets.addresses,
                ],
            )
            .await
            .context("Could not store stability pool targets")?;

        transaction
            .execute(
                "INSERT INTO amm_pool_liquidity_targets(
                    chain_type,
                    chain_id,
                    campaign_id,
                    amm,
                    dex,
                    pool_id,
                    invert_tokens,
                    weight_target_token,
                    weight_target_token0,
                    price_range_from,
                    price_range_to
                )
                SELECT
                    $1,
                    $2,
                    id,
                    amm,
                    dex,
                    pool_id,
                    invert_tokens,
                    weight_target_token,
                    weight_target_token0,
                    price_range_from,
                    price_range_to
                FROM UNNEST(
                    $3::INTEGER[],
                    $4::VARCHAR[],
                    $5::VARCHAR[],
                    $6::BYTEA[],
                    $7::BOOLEAN[],
                    $8::BYTEA[],
                    $9::BOOLEAN[],
                    $10::INTEGER[],
                    $11::INTEGER[]
                )
                AS t(
                    id,
                    amm,
                    dex,
                    pool_id,
                    invert_tokens,
                    weight_target_token,
                    weight_target_token0,
                    price_range_from,
                    price_range_to
                )
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.amm_pool_liquidity_targets.campaign_ids,
                    &params.amm_pool_liquidity_targets.amms,
                    &params.amm_pool_liquidity_targets.dexes,
                    &params.amm_pool_liquidity_targets.pool_ids,
                    &params.amm_pool_liquidity_targets.invert_tokens,
                    &params.amm_pool_liquidity_targets.weight_target_tokens,
                    &params.amm_pool_liquidity_targets.weight_target_token0s,
                    &params.amm_pool_liquidity_targets.price_range_from,
                    &params.amm_pool_liquidity_targets.price_range_to,
                ],
            )
            .await
            .context("Could not store AMM pool liquidity targets")?;

        transaction
            .execute(
                "INSERT INTO amm_pool_net_swap_volume_targets(chain_type, chain_id, campaign_id, pool_id, token_address, token_decimals)
                SELECT $1, $2, id, pool_id, token_address, token_decimals
                FROM UNNEST($3::INTEGER[], $4::BYTEA[], $5::BYTEA[], $6::INTEGER[])
                AS t(id, pool_id, token_address, token_decimals)
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.amm_pool_net_swap_volume_targets.campaign_ids,
                    &params.amm_pool_net_swap_volume_targets.pool_ids,
                    &params.amm_pool_net_swap_volume_targets.token_addresses,
                    &params.amm_pool_net_swap_volume_targets.token_decimals,
                ],
            )
            .await
            .context("Could not store AMM pool net swap volume targets")?;

        transaction
            .execute(
                "INSERT INTO gmx_v1_liquidity_targets(chain_type, chain_id, campaign_id, brand)
                SELECT $1, $2, id, brand
                FROM UNNEST($3::INTEGER[], $4::VARCHAR[])
                AS t(id, brand)
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.gmx_v1_targets.campaign_ids,
                    &params.gmx_v1_targets.brands,
                ],
            )
            .await
            .context("Could not store GMX v1 liquidity targets")?;

        transaction
            .execute(
                "INSERT INTO odyssey_targets(chain_type, chain_id, campaign_id, brand, strategy_id, asset)
                SELECT $1, $2, id, brand, strategy_id, asset
                FROM UNNEST($3::INTEGER[], $4::VARCHAR[], $5::INT[], $6::BYTEA[])
                AS t(id, brand, strategy_id, asset)
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.odyssey_targets.campaign_ids,
                    &params.odyssey_targets.brands,
                    &params.odyssey_targets.strategy_ids,
                    &params.odyssey_targets.assets,
                ],
            )
            .await
            .context("Could not store Odyssey targets")?;

        transaction
            .execute(
                "INSERT INTO chateau_targets(chain_type, chain_id, campaign_id, brand)
                SELECT $1, $2, id, brand
                FROM UNNEST($3::INTEGER[], $4::VARCHAR[])
                AS t(id, brand)
                ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &params.chateau_targets.campaign_ids,
                    &params.chateau_targets.brands,
                ],
            )
            .await
            .context("Could not store Chateau targets")?;

        for blacklist in params.blacklists {
            transaction
                .execute(
                    "INSERT INTO blacklists(chain_type, chain_id, campaign_id, items)
                    VALUES ($1, $2, $3, $4)
                    ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &blacklist.campaign_id,
                        &blacklist.items,
                    ],
                )
                .await
                .context("Could not store blacklist")?;
        }

        transaction
            .commit()
            .await
            .context("Could not commit transaction")?;

        Ok(stored)
    }

    async fn store_liquidity_land_configs(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        liquidity_land_configs: HashMap<String, LiquidityLandConfig>,
    ) -> anyhow::Result<u64> {
        #[derive(Default)]
        struct StoreParams {
            brands: Vec<String>,
            endpoints: Vec<String>,
            multipliers: Vec<f64>,
        }

        let mut params = StoreParams::default();

        for (brand, config) in liquidity_land_configs {
            params.brands.push(brand);
            params.endpoints.push(config.endpoint);
            params.multipliers.push(config.multiplier);
        }

        let stored = self
            .0
            .get()
            .await?
            .execute(
            "INSERT INTO liquidity_land_configs(chain_type, chain_id, brand, \"endpoint\", multiplier)
            SELECT $1, $2, brand, \"endpoint\", multiplier
            FROM UNNEST($3::VARCHAR[], $4::VARCHAR[], $5::DOUBLE PRECISION[])
            AS t(brand, \"endpoint\", multiplier)
            ON CONFLICT (chain_type, chain_id, brand)
            DO UPDATE SET \"endpoint\" = EXCLUDED.endpoint, multiplier = EXCLUDED.multiplier",
            &[
                &chain_type,
                &chain_id,
                &params.brands,
                &params.endpoints,
                &params.multipliers,
            ],
        )
        .await.context("Could not store Liquidity Land configs")?;

        Ok(stored)
    }

    async fn get_processable_campaigns(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        update_time: &NaiveDateTime,
    ) -> anyhow::Result<Vec<Campaign>> {
        let rows = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?
            .query_typed(
                "SELECT 
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.brand,
                    c.from,
                    c.to,
                    c.updated_at,
                    c.interval_seconds,
                    c.multiplier,
                    lv2dt.collateral_address AS liquity_v2_debt_collateral_address,
                    lv2st.collateral_address AS liquity_v2_stability_pool_collateral_address,
                    alt.pool_id AS amm_liquidity_target_pool_id,
                    alt.amm AS amm_liquidity_target_amm,
                    alt.dex AS amm_liquidity_target_dex,
                    alt.invert_tokens AS amm_liquidity_target_invert_tokens,
                    alt.weight_target_token AS amm_liquidity_target_weight_target_token,
                    alt.price_range_from AS amm_liquidity_target_price_range_from,
                    alt.price_range_to AS amm_liquidity_target_price_range_to,
                    ansvt.pool_id AS amm_net_swap_volume_target_pool_id,
                    ansvt.token_address AS amm_net_swap_volume_target_token_address,
                    ansvt.token_decimals AS amm_net_swap_volume_target_token_decimals,
                    gv1lt.brand AS gmx_v1_liquidity_target_brand,
                    ot.brand AS odyssey_target_brand,
                    ot.strategy_id AS odyssey_target_strategy_id,
                    ot.asset AS odyssey_target_asset,
                    ct.brand AS chateau_target_brand
                FROM campaigns c
                    LEFT JOIN liquity_v2_debt_targets lv2dt ON c.id = lv2dt.campaign_id
                        AND c.chain_type = lv2dt.chain_type
                        AND c.chain_id = lv2dt.chain_id
                    LEFT JOIN liquity_v2_stability_pool_targets lv2st ON c.id = lv2st.campaign_id
                        AND c.chain_type = lv2st.chain_type
                        AND c.chain_id = lv2st.chain_id
                    LEFT JOIN amm_pool_liquidity_targets alt ON c.id = alt.campaign_id
                        AND c.chain_type = alt.chain_type
                        AND c.chain_id = alt.chain_id
                    LEFT JOIN amm_pool_net_swap_volume_targets ansvt ON c.id = ansvt.campaign_id
                        AND c.chain_type = ansvt.chain_type
                        AND c.chain_id = ansvt.chain_id
                    LEFT JOIN gmx_v1_liquidity_targets gv1lt ON c.id = gv1lt.campaign_id
                        AND c.chain_type = gv1lt.chain_type
                        AND c.chain_id = gv1lt.chain_id
                    LEFT JOIN odyssey_targets ot ON c.id = ot.campaign_id
                        AND c.chain_type = ot.chain_type
                        AND c.chain_id = ot.chain_id
                    LEFT JOIN chateau_targets ct ON c.id = ct.campaign_id
                        AND c.chain_type = ct.chain_type
                        AND c.chain_id = ct.chain_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.from <= $3
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&update_time, Type::TIMESTAMP),
                ],
            )
            .await
            .context("Could not fetch processable campaigns from the database")?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            let id = row.try_get("id")?;

            let target = if let Some(address) =
                row.try_get::<_, Option<Address>>("liquity_v2_debt_collateral_address")?
            {
                CampaignTarget::LiquityV2Debt(LiquityCollateralTarget {
                    collateral: address,
                })
            } else if let Some(address) =
                row.try_get::<_, Option<Address>>("liquity_v2_stability_pool_collateral_address")?
            {
                CampaignTarget::LiquityV2StabilityPool(LiquityCollateralTarget {
                    collateral: address,
                })
            } else if let Some(pool_id) =
                row.try_get::<_, Option<AmmPoolId>>("amm_liquidity_target_pool_id")?
            {
                let price_range_from =
                    row.try_get::<_, Option<i32>>("amm_liquidity_target_price_range_from")?;
                let price_range = if let Some(from) = price_range_from {
                    Some(PriceRange {
                        from,
                        to: row.try_get("amm_liquidity_target_price_range_to")?,
                    })
                } else {
                    None
                };

                CampaignTarget::AmmPoolLiquidity(AmmPoolLiquidityTarget {
                    amm: row.try_get("amm_liquidity_target_amm")?,
                    dex: row.try_get("amm_liquidity_target_dex")?,
                    pool_id,
                    invert_tokens: row.try_get("amm_liquidity_target_invert_tokens")?,
                    weight_target_token: row.try_get::<_, Option<Address>>(
                        "amm_liquidity_target_weight_target_token",
                    )?,
                    weight_target_token0: None,
                    price_range,
                })
            } else if let Some(target_token_address) =
                row.try_get::<_, Option<Address>>("amm_net_swap_volume_target_token_address")?
            {
                CampaignTarget::AmmPoolNetSwapVolume(AmmPoolNetSwapVolumeTarget {
                    pool_id: row.try_get("amm_net_swap_volume_target_pool_id")?,
                    token_address: target_token_address,
                    token_decimals: row.try_get("amm_net_swap_volume_target_token_decimals")?,
                })
            } else if let Some(brand) =
                row.try_get::<_, Option<String>>("gmx_v1_liquidity_target_brand")?
            {
                CampaignTarget::GmxV1Liquidity(GmxV1Target { brand })
            } else if let Some(brand) = row.try_get::<_, Option<String>>("odyssey_target_brand")? {
                CampaignTarget::Odyssey(OdysseyTarget {
                    brand,
                    strategy_id: row.try_get("odyssey_target_strategy_id")?,
                    asset: row.try_get("odyssey_target_asset")?,
                })
            } else if let Some(brand) = row.try_get::<_, Option<String>>("chateau_target_brand")? {
                CampaignTarget::ChateauNetMint(ChateauTarget { brand })
            } else {
                anyhow::bail!("No target for campaigns with id {id}");
            };

            campaigns.push(Campaign {
                chain_type: row.try_get("chain_type")?,
                chain_id: row.try_get("chain_id")?,
                id,
                brand: row.try_get("brand")?,
                from: row.try_get("from")?,
                to: row.try_get("to")?,
                updated_at: row.try_get("updated_at")?,
                target,
                interval_seconds: row.try_get("interval_seconds")?,
                multiplier: row.try_get("multiplier")?,
            });
        }

        Ok(campaigns)
    }

    async fn get_campaign_base_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
    ) -> anyhow::Result<BasePositions> {
        let mut positions = Positions::<(), BasePosition>::default();

        let rows = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    last_accrued_at,
                    weight,
                    minimum_weight,
                    tokenized_vault_id
                FROM base_positions
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::INT4),
                ],
            )
            .await
            .context("Could not fetch base position campaigns from the database")?;

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            let tokenized_vault_id: Option<Vec<u8>> = row.try_get("tokenized_vault_id")?;

            positions.insert_base_position(BasePosition {
                id: id.into(),
                owner: row.try_get("owner")?,
                last_accrued_at: row.try_get("last_accrued_at")?,
                weight: row.try_get("weight")?,
                minimum_weight: row.try_get("minimum_weight")?,
                tokenized_vault_id: tokenized_vault_id.map(Bytes::from),
            })
        }

        let tokenized_vault_ids: Vec<Vec<u8>> = positions
            .tokenized_vault_ids()
            .into_iter()
            .map(|id| id.0.to_vec())
            .collect();

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    owner,
                    last_accrued_at,
                    weight,
                    minimum_weight,
                    shares,
                    vault_id
                FROM tokenized_vault_positions
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3
                    AND vault_id IN (SELECT UNNEST($4::BYTEA[]))",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::INT4),
                    (&tokenized_vault_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        for row in rows.into_iter() {
            let tokenized_vault_id: Vec<u8> = row.try_get("vault_id")?;

            positions.insert_tokenized_vault_position(
                row.try_get("owner")?,
                row.try_get("last_accrued_at")?,
                Some(row.try_get("weight")?),
                Some(row.try_get("minimum_weight")?),
                row.try_get("shares")?,
                Bytes::from(tokenized_vault_id),
            )?;
        }

        Ok(positions)
    }

    async fn get_campaign_concentrated_liquidity_amm_pool_and_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
    ) -> anyhow::Result<
        Option<(
            ConcentratedLiquidityAmmPool,
            ConcentratedLiquidityAmmPoolPositions,
        )>,
    > {
        let row = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?
            .query_opt(
                "SELECT
                    token0_address,
                    token0_decimals,
                    token1_address,
                    token1_decimals,
                    tick,
                    sqrt_price_x96
                FROM concentrated_liquidity_amm_pools
                WHERE chain_type = $1 AND chain_id = $2 AND campaign_id = $3",
                &[&chain_type, &chain_id, &campaign_id],
            )
            .await
            .context("Could not fetch concentrated liquidity AMM pool from the database")?;

        if row.is_none() {
            return Ok(None);
        }

        let row = row.unwrap();
        let amm_pool = ConcentratedLiquidityAmmPool {
            token0: TokenAddressWithDecimals {
                address: row.try_get("token0_address")?,
                decimals: row.try_get("token0_decimals")?,
            },
            token1: TokenAddressWithDecimals {
                address: row.try_get("token1_address")?,
                decimals: row.try_get("token1_decimals")?,
            },
            tick: row.try_get("tick")?,
            sqrt_price_x96: row.try_get("sqrt_price_x96")?,
        };

        let rows = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?
            .query_typed(
                "SELECT 
                    id,
                    owner,
                    last_accrued_at,
                    weight,
                    minimum_weight,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    tokenized_vault_id
                FROM concentrated_liquidity_amm_pool_positions
                WHERE chain_type  = $1
                    AND chain_id = $2
                    AND campaign_id = $3",
                &[(&chain_type, Type::VARCHAR), (&chain_id, Type::INT4), (&campaign_id, Type::INT4)],
            )
            .await
            .context("Could not fetch campaign concentrated liquidity AMM pool positions from the database")?;

        let mut positions = Positions::<
            ConcentratedAmmPoolPositionWeightData,
            ConcentratedLiquidityAmmPoolPosition,
        >::default();

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            let tokenized_vault_id = row
                .try_get::<_, Option<Vec<u8>>>("tokenized_vault_id")?
                .map(Bytes::from);

            positions.insert_base_position(ConcentratedLiquidityAmmPoolPosition {
                base: BasePosition {
                    id: id.into(),
                    owner: row.try_get("owner")?,
                    last_accrued_at: row.try_get("last_accrued_at")?,
                    weight: row.try_get("weight")?,
                    minimum_weight: row.try_get("minimum_weight")?,
                    tokenized_vault_id,
                },
                lower_tick: row.try_get("lower_tick")?,
                upper_tick: row.try_get("upper_tick")?,
                liquidity: row.try_get("liquidity")?,
            })
        }

        let tokenized_vault_ids: Vec<Vec<u8>> = positions
            .tokenized_vault_ids()
            .into_iter()
            .map(|id| id.0.to_vec())
            .collect();

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    owner,
                    last_accrued_at,
                    weight,
                    minimum_weight,
                    shares,
                    vault_id
                FROM tokenized_vault_positions
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3
                    AND vault_id IN (SELECT UNNEST($4::BYTEA[]))",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::INT4),
                    (&tokenized_vault_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        for row in rows.into_iter() {
            let tokenized_vault_id: Vec<u8> = row.try_get("vault_id")?;

            positions.insert_tokenized_vault_position(
                row.try_get("owner")?,
                row.try_get("last_accrued_at")?,
                Some(row.try_get("weight")?),
                Some(row.try_get("minimum_weight")?),
                row.try_get("shares")?,
                Bytes::from(tokenized_vault_id),
            )?;
        }

        Ok(Some((amm_pool, positions)))
    }

    async fn get_campaign_full_range_liquidity_amm_pool_and_positions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
    ) -> anyhow::Result<
        Option<(
            FullRangeLiquidityAmmPool,
            FullRangeLiquidityAmmPoolPositions,
        )>,
    > {
        let rows = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?
            .query(
                "SELECT 
                    p.liquidity,
                    t.address,
                    t.tvl
                FROM full_range_liquidity_amm_pools p
                    JOIN full_range_liquidity_amm_pool_tokens t ON p.chain_type = t.chain_type
                        AND p.chain_id = t.chain_id
                        AND p.campaign_id = t.campaign_id                    
                WHERE p.chain_type = $1 AND p.chain_id = $2 AND p.campaign_id = $3",
                &[&chain_type, &chain_id, &campaign_id],
            )
            .await
            .context("Could not fetch full range liquidity AMM pool")?;

        if rows.is_empty() {
            return Ok(None);
        }

        let mut amm_pool = FullRangeLiquidityAmmPool {
            liquidity: U256::ZERO,
            tokens: vec![],
        };
        for row in rows {
            amm_pool.liquidity = row.try_get("liquidity")?;
            amm_pool.tokens.push(TokenAddressWithTvl {
                address: row.try_get("address")?,
                tvl: row.try_get("tvl")?,
            });
        }

        let rows = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?
            .query_typed(
                "SELECT 
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        liquidity,
                        tokenized_vault_id
                    FROM full_range_liquidity_amm_pool_positions
                    WHERE chain_type = $1
                        AND chain_id = $2
                        AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::INT4),
                ],
            )
            .await
            .context("Could not fetch full range liquidity AMM pool positions")?;

        let mut positions = Positions::<
            FullRangeAmmPoolPositionWeightData,
            FullRangeLiquidityAmmPoolPosition,
        >::default();

        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id")?;
            let tokenized_vault_id = row
                .try_get::<_, Option<Vec<u8>>>("tokenized_vault_id")?
                .map(Bytes::from);

            positions.insert_base_position(FullRangeLiquidityAmmPoolPosition {
                base: BasePosition {
                    id: id.into(),
                    owner: row.try_get("owner")?,
                    last_accrued_at: row.try_get("last_accrued_at")?,
                    weight: row.try_get("weight")?,
                    minimum_weight: row.try_get("minimum_weight")?,
                    tokenized_vault_id,
                },
                liquidity: row.try_get("liquidity")?,
            })
        }

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    owner,
                    last_accrued_at,
                    weight,
                    minimum_weight,
                    shares,
                    vault_id
                FROM tokenized_vault_positions
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND campaign_id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::INT4),
                ],
            )
            .await?;

        for row in rows.into_iter() {
            let tokenized_vault_id: Vec<u8> = row.try_get("vault_id")?;

            positions.insert_tokenized_vault_position(
                row.try_get("owner")?,
                row.try_get("last_accrued_at")?,
                Some(row.try_get("weight")?),
                Some(row.try_get("minimum_weight")?),
                row.try_get("shares")?,
                Bytes::from(tokenized_vault_id),
            )?;
        }

        Ok(Some((amm_pool, positions)))
    }

    async fn save_processed_campaign(
        &self,
        processed_campaign: ProcessedCampaign,
    ) -> anyhow::Result<()> {
        let mut client = self
            .0
            .get()
            .await
            .context("Could not connect to the database")?;
        let transaction = client
            .transaction()
            .await
            .context("Could not initialize transaction")?;

        let distributions: Vec<(Address, f64)> =
            processed_campaign.point_distributions.into_iter().collect();
        for chunk in distributions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            struct Params {
                accounts: Vec<Address>,
                amounts: Vec<f64>,
            }

            let params = chunk.iter().fold(
                Params {
                    accounts: vec![],
                    amounts: vec![],
                },
                |mut acc, (address, amount)| {
                    acc.accounts.push(*address);
                    acc.amounts.push(*amount);
                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO distributions(chain_type, chain_id, campaign_id, account, amount)
                    SELECT $1, $2, $3, account, amount
                    FROM UNNEST($4::BYTEA[], $5::DOUBLE PRECISION[])
                    AS t(account, amount)
                    ON CONFLICT (chain_type, chain_id, campaign_id, account)
                    DO UPDATE
                    SET amount = distributions.amount + EXCLUDED.amount",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .await
                .context("Could not store updated distributions")?;
        }

        for chunk in processed_campaign
            .point_distribution_snapshots
            .chunks(DB_MAX_RECORDS_CHUNK_SIZE)
        {
            struct Params {
                timestamps: Vec<NaiveDateTime>,
                accounts: Vec<Address>,
                amounts: Vec<f64>,
            }

            let params = chunk.iter().fold(
                Params {
                    timestamps: vec![],
                    accounts: vec![],
                    amounts: vec![],
                },
                |mut acc, snapshot| {
                    acc.timestamps.push(snapshot.timestamp);
                    acc.accounts.push(snapshot.account);
                    acc.amounts.push(snapshot.amount);
                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO distribution_snapshots(
                        chain_type,
                        chain_id,
                        campaign_id,
                        \"timestamp\",
                        account,
                        amount
                    )
                    SELECT
                        $1,
                        $2,
                        $3,
                        \"timestamp\",
                        account,
                        amount
                    FROM UNNEST(
                        $4::TIMESTAMP[],
                        $5::BYTEA[],
                        $6::DOUBLE PRECISION[]
                    )
                    AS t(
                        \"timestamp\",
                        account,
                        amount
                    )
                    ON CONFLICT (chain_type, chain_id, campaign_id, \"timestamp\")
                    DO NOTHING",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &params.timestamps,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .await
                .context("Could not store distribution snapshots")?;
        }

        struct UpdateBasePositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<Address>,
            last_accrued_ats: Vec<NaiveDateTime>,
            weights: Vec<f64>,
            minimum_weights: Vec<f64>,
            tokenized_vault_ids: Vec<Option<&'a [u8]>>,
        }

        let mut tokenized_vault_positions: Vec<TokenizedVaultPosition> = vec![];

        let (base_positions, base_tokenized_vault_positions) =
            processed_campaign.base_positions.finalize();
        tokenized_vault_positions.extend(base_tokenized_vault_positions);

        for chunk in base_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdateBasePositionsParams {
                    ids: vec![],
                    owners: vec![],
                    last_accrued_ats: vec![],
                    weights: vec![],
                    minimum_weights: vec![],
                    tokenized_vault_ids: vec![],
                },
                |mut acc, position| {
                    acc.ids.push(&position.id);
                    acc.owners.push(position.owner);
                    acc.last_accrued_ats.push(position.last_accrued_at);
                    acc.weights.push(position.weight);
                    acc.minimum_weights.push(position.minimum_weight);
                    acc.tokenized_vault_ids
                        .push(position.tokenized_vault_id.as_ref().map(|id| &*id.0));

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO base_positions(
                        chain_type,
                        chain_id,
                        campaign_id,
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        tokenized_vault_id
                    )
                    SELECT
                        $1,
                        $2,
                        $3,
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        tokenized_vault_id
                    FROM UNNEST (
                        $4::BYTEA[],
                        $5::BYTEA[],
                        $6::TIMESTAMP[],
                        $7::DOUBLE PRECISION[],
                        $8::DOUBLE PRECISION[],
                        $9::BYTEA[]
                    )
                    AS t(
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        tokenized_vault_id
                    )
                    ON CONFLICT (chain_type, chain_id, campaign_id, id)
                    DO UPDATE SET
                        owner = EXCLUDED.owner,
                        last_accrued_at = EXCLUDED.last_accrued_at,
                        weight = EXCLUDED.weight,
                        minimum_weight = EXCLUDED.minimum_weight",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &params.ids,
                        &params.owners,
                        &params.last_accrued_ats,
                        &params.weights,
                        &params.minimum_weights,
                        &params.tokenized_vault_ids,
                    ],
                )
                .await
                .context("Could not store updated base positions")?;
        }

        struct UpdateConcentratedLiquidityAmmPoolPositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<Address>,
            last_accrued_ats: Vec<NaiveDateTime>,
            weights: Vec<f64>,
            minimum_weights: Vec<f64>,
            lower_ticks: Vec<i32>,
            upper_ticks: Vec<i32>,
            liquidities: Vec<U256>,
            tokenized_vault_ids: Vec<Option<&'a [u8]>>,
        }

        let (concentrated_positions, concentrated_tokenized_vault_positions) = processed_campaign
            .concentrated_liquidity_amm_pool_positions
            .finalize();
        tokenized_vault_positions.extend(concentrated_tokenized_vault_positions);

        for chunk in concentrated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdateConcentratedLiquidityAmmPoolPositionsParams {
                    ids: vec![],
                    owners: vec![],
                    last_accrued_ats: vec![],
                    weights: vec![],
                    minimum_weights: vec![],
                    lower_ticks: vec![],
                    upper_ticks: vec![],
                    liquidities: vec![],
                    tokenized_vault_ids: vec![],
                },
                |mut acc, position| {
                    acc.ids.push(&position.base.id);
                    acc.owners.push(position.base.owner);
                    acc.last_accrued_ats.push(position.base.last_accrued_at);
                    acc.weights.push(position.base.weight);
                    acc.minimum_weights.push(position.base.minimum_weight);
                    acc.lower_ticks.push(position.lower_tick);
                    acc.upper_ticks.push(position.upper_tick);
                    acc.liquidities.push(position.liquidity);
                    acc.tokenized_vault_ids
                        .push(position.base.tokenized_vault_id.as_ref().map(|id| &*id.0));

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO concentrated_liquidity_amm_pool_positions(
                        chain_type,
                        chain_id,
                        campaign_id,
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        lower_tick,
                        upper_tick,
                        liquidity,
                        tokenized_vault_id
                    )
                    SELECT
                        $1,
                        $2,
                        $3,
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        lower_tick,
                        upper_tick,
                        liquidity,
                        tokenized_vault_id
                    FROM UNNEST (
                        $4::BYTEA[],
                        $5::BYTEA[],
                        $6::TIMESTAMP[],
                        $7::DOUBLE PRECISION[],
                        $8::DOUBLE PRECISION[],
                        $9::INTEGER[],
                        $10::INTEGER[],
                        $11::NUMERIC[],
                        $12::BYTEA[]
                    )
                    AS t(
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        lower_tick,
                        upper_tick,
                        liquidity,
                        tokenized_vault_id
                    )
                    ON CONFLICT (chain_type, chain_id, campaign_id, id)
                    DO UPDATE SET
                        owner = EXCLUDED.owner,
                        liquidity = EXCLUDED.liquidity,
                        last_accrued_at = EXCLUDED.last_accrued_at,
                        weight = EXCLUDED.weight,
                        minimum_weight = EXCLUDED.minimum_weight,
                        tokenized_vault_id = EXCLUDED.tokenized_vault_id",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &params.ids,
                        &params.owners,
                        &params.last_accrued_ats,
                        &params.weights,
                        &params.minimum_weights,
                        &params.lower_ticks,
                        &params.upper_ticks,
                        &params.liquidities,
                        &params.tokenized_vault_ids,
                    ],
                )
                .await
                .context("Could not store updated concentrated liquidity AMM pool positions")?;
        }

        struct UpdateFullRangeLiquidityAmmPoolPositionsParams<'a> {
            ids: Vec<&'a [u8]>,
            owners: Vec<Address>,
            last_accrued_ats: Vec<NaiveDateTime>,
            weights: Vec<f64>,
            minimum_weights: Vec<f64>,
            liquidities: Vec<U256>,
            tokenized_vault_ids: Vec<Option<&'a [u8]>>,
        }

        let (full_range_liquidity_amm_pool_positions, full_range_tokenized_vault_positions) =
            processed_campaign
                .full_range_liquidity_amm_pool_positions
                .finalize();
        tokenized_vault_positions.extend(full_range_tokenized_vault_positions);

        for chunk in full_range_liquidity_amm_pool_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = chunk.iter().fold(
                UpdateFullRangeLiquidityAmmPoolPositionsParams {
                    ids: vec![],
                    owners: vec![],
                    last_accrued_ats: vec![],
                    weights: vec![],
                    minimum_weights: vec![],
                    liquidities: vec![],
                    tokenized_vault_ids: vec![],
                },
                |mut acc, position| {
                    acc.ids.push(&position.base.id);
                    acc.owners.push(position.base.owner);
                    acc.last_accrued_ats.push(position.base.last_accrued_at);
                    acc.weights.push(position.base.weight);
                    acc.minimum_weights.push(position.base.minimum_weight);
                    acc.liquidities.push(position.liquidity);
                    acc.tokenized_vault_ids
                        .push(position.base.tokenized_vault_id.as_ref().map(|id| &*id.0));

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO full_range_liquidity_amm_pool_positions(\
                        chain_type,
                        chain_id,
                        campaign_id,
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        liquidity,
                        tokenized_vault_id
                    )
                    SELECT
                        $1,
                        $2,
                        $3,
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        liquidity,
                        tokenized_vault_id
                    FROM UNNEST (
                        $4::BYTEA[],
                        $5::BYTEA[],
                        $6::TIMESTAMP[],
                        $7::DOUBLE PRECISION[],
                        $8::DOUBLE PRECISION[],
                        $9::NUMERIC[],
                        $10::BYTEA[]
                    )
                    AS t(
                        id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        liquidity,
                        tokenized_vault_id
                    )
                    ON CONFLICT (chain_type, chain_id, campaign_id, id)
                    DO UPDATE SET
                        owner = EXCLUDED.owner,
                        liquidity = EXCLUDED.liquidity,
                        last_accrued_at = EXCLUDED.last_accrued_at,
                        weight = EXCLUDED.weight,
                        minimum_weight = EXCLUDED.minimum_weight",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &params.ids,
                        &params.owners,
                        &params.last_accrued_ats,
                        &params.weights,
                        &params.minimum_weights,
                        &params.liquidities,
                        &params.tokenized_vault_ids,
                    ],
                )
                .await
                .context("Could not store updated full range liquidity AMM pool positions")?;
        }

        struct UpdateTokenizedVaultPositionsParams<'a> {
            pub owners: Vec<Address>,
            pub last_accrued_ats: Vec<NaiveDateTime>,
            pub weights: Vec<f64>,
            pub minimum_weights: Vec<f64>,
            pub shares: Vec<U256>,
            pub vault_ids: Vec<&'a [u8]>,
        }

        for updates in tokenized_vault_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            let params = updates.iter().fold(
                UpdateTokenizedVaultPositionsParams {
                    owners: vec![],
                    last_accrued_ats: vec![],
                    weights: vec![],
                    minimum_weights: vec![],
                    shares: vec![],
                    vault_ids: vec![],
                },
                |mut acc, position| {
                    acc.owners.push(position.base.owner);
                    acc.last_accrued_ats.push(position.base.last_accrued_at);
                    acc.weights.push(position.base.weight);
                    acc.minimum_weights.push(position.base.minimum_weight);
                    acc.shares.push(position.shares);
                    acc.vault_ids.push(&*position.vault_id.0);

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO tokenized_vault_positions(
                        chain_type,
                        chain_id,
                        campaign_id,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        shares,
                        vault_id
                    )
                    SELECT 
                        $1,
                        $2,
                        $3,
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        shares,
                        vault_id
                    FROM UNNEST (
                        $4::BYTEA[],
                        $5::TIMESTAMP[],
                        $6::DOUBLE PRECISION[],
                        $7::DOUBLE PRECISION[],
                        $8::NUMERIC[],
                        $9::BYTEA[]
                    ) AS t(
                        owner,
                        last_accrued_at,
                        weight,
                        minimum_weight,
                        shares,
                        vault_id
                    )
                    ON CONFLICT (
                        chain_type,
                        chain_id,
                        campaign_id,
                        owner
                    )
                    DO UPDATE
                    SET
                        owner = EXCLUDED.owner,
                        shares = EXCLUDED.shares,
                        last_accrued_at = EXCLUDED.last_accrued_at,
                        weight = EXCLUDED.weight,
                        minimum_weight = EXCLUDED.minimum_weight,
                        vault_id = EXCLUDED.vault_id",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &params.owners,
                        &params.last_accrued_ats,
                        &params.weights,
                        &params.minimum_weights,
                        &params.shares,
                        &params.vault_ids,
                    ],
                )
                .await?;
        }

        if let Some(amm_pool) = processed_campaign.concentrated_liquidity_amm_pool {
            transaction
                .execute(
                    "INSERT INTO concentrated_liquidity_amm_pools(
                        chain_type,
                        chain_id,
                        campaign_id,
                        token0_address,
                        token0_decimals,
                        token1_address,
                        token1_decimals,
                        tick,
                        sqrt_price_x96
                    )
                    VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
                    ON CONFLICT (chain_type, chain_id, campaign_id)
                    DO UPDATE SET tick = EXCLUDED.tick, sqrt_price_x96 = EXCLUDED.sqrt_price_x96",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &amm_pool.token0.address,
                        &amm_pool.token0.decimals,
                        &amm_pool.token1.address,
                        &amm_pool.token1.decimals,
                        &amm_pool.tick,
                        &amm_pool.sqrt_price_x96,
                    ],
                )
                .await
                .context("Could not store updated concentrated liquidity AMM pools")?;
        }

        if let Some(amm_pool) = processed_campaign.full_range_liquidity_amm_pool {
            transaction
                .execute(
                    "INSERT INTO full_range_liquidity_amm_pools(chain_type, chain_id, campaign_id, liquidity)
                    VALUES ($1, $2, $3, $4)
                    ON CONFLICT (chain_type, chain_id, campaign_id) DO UPDATE SET liquidity = EXCLUDED.liquidity",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &amm_pool.liquidity
                    ],
                )
                .await
                .context("Could not store updated full range liquidity AMM pools")?;

            let mut addresses = vec![];
            let mut tvls = vec![];
            for token in amm_pool.tokens {
                addresses.push(token.address);
                tvls.push(token.tvl);
            }

            transaction
                .execute(
                    "INSERT INTO full_range_liquidity_amm_pool_tokens(chain_type, chain_id, campaign_id, address, tvl)
                    SELECT $1, $2, $3, address, tvl
                    FROM UNNEST($4::BYTEA[], $5::DOUBLE PRECISION[])
                    AS t(address, tvl)
                    ON CONFLICT (chain_type, chain_id, campaign_id, address)
                    DO UPDATE SET tvl = EXCLUDED.tvl;",
                    &[
                        &processed_campaign.campaign.chain_type,
                        &processed_campaign.campaign.chain_id,
                        &processed_campaign.campaign.id,
                        &addresses,
                        &tvls,
                    ],
                )
                .await
                .context("Could not store full range liquidity AMM pool tokens")?;
        }

        transaction
            .execute(
                "INSERT INTO api_datas(chain_type, chain_id, campaign_id, usd_tvl) VALUES ($1, $2, $3, $4)",
                &[
                    &processed_campaign.campaign.chain_type,
                    &processed_campaign.campaign.chain_id,
                    &processed_campaign.campaign.id,
                    &processed_campaign.usd_tvl,
                ],
            )
            .await
            .context("Could not insert new API data")?;

        transaction
            .execute(
                "UPDATE campaigns SET updated_at = $1 WHERE chain_type = $2 AND chain_id = $3 AND id = $4",
                &[
                    &processed_campaign.campaign.updated_at,
                    &processed_campaign.campaign.chain_type,
                    &processed_campaign.campaign.chain_id,
                    &processed_campaign.campaign.id,
                ],
            )
            .await
            .context("Could not store updated campaigns")?;

        transaction
            .commit()
            .await
            .context("Could not commit transaction")?;

        Ok(())
    }
}
