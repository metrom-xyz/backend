use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, amm::Amm, amm_pool_id::AmmPoolId, campaign_kind::CampaignKind,
    chain_type::ChainType, specification::Specification,
};
use metrom_data_sources::traits::metrom::IndexedCampaignDistributables;
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::constants::CAMPAIGNS_CHECKPOINT_ID;

use super::Db;

pub struct IndexedCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub valid: bool,
    pub created_at: NaiveDateTime,
    pub kind: CampaignKind,
}

pub struct IndexedAmmPool {
    pub id: AmmPoolId,
    pub dex: String,
    pub amm: Amm,
}

pub struct IndexedLiquityV2Target {
    pub brand: String,
    pub collateral_address: Address,
}

pub struct IndexedGmxV1Target {
    pub brand: String,
}

pub struct IndexedAaveV3Target {
    pub brand: String,
    pub market_address: Address,
    pub collateral_address: Address,
}

pub struct IndexedAaveV3BridgeAndSupplyTarget {
    pub bridge_brand: String,
    pub aave_v3_brand: String,
    pub aave_v3_market_address: Address,
    pub aave_v3_collateral_address: Address,
    pub boosting_factor: U256,
}

pub struct IndexedHoldFungibleAssetTarget {
    pub asset_address: Address,
    pub staking_asset_addresses: Vec<Address>,
}

pub enum IndexedTarget {
    Empty, // Really only used for testing purposes
    AmmPoolLiquidity(IndexedAmmPool),
    LiquityV2Debt(IndexedLiquityV2Target),
    LiquityV2StabilityPool(IndexedLiquityV2Target),
    GmxV1Liquidity(IndexedGmxV1Target),
    AaveV3Supply(IndexedAaveV3Target),
    AaveV3Borrow(IndexedAaveV3Target),
    AaveV3NetSupply(IndexedAaveV3Target),
    AaveV3BridgeAndSupply(IndexedAaveV3BridgeAndSupplyTarget),
    JumperWhitelistedAmmPoolLiquidity(IndexedAmmPool),
    HoldFungibleAsset(IndexedHoldFungibleAssetTarget),
}

pub struct IndexedReward {
    pub token_address: Address,
    pub amount: U256,
}

pub enum IndexedDistributables {
    Rewards(Vec<IndexedReward>),
    Points(U256),
}

impl From<IndexedCampaignDistributables> for IndexedDistributables {
    fn from(value: IndexedCampaignDistributables) -> Self {
        match value {
            IndexedCampaignDistributables::Rewards(rewards) => Self::Rewards(
                rewards
                    .into_iter()
                    .map(|reward| IndexedReward {
                        token_address: reward.token,
                        amount: reward.amount,
                    })
                    .collect(),
            ),
            IndexedCampaignDistributables::Points(points) => Self::Points(points),
        }
    }
}

pub struct IndexingBundle {
    pub campaign: IndexedCampaign,
    pub target: Option<IndexedTarget>, // None if the campaign is invalid
    pub specification: Option<Specification>,
    pub distributables: IndexedDistributables,
}

struct InsertCampaignsParams {
    pub ids: Vec<B256>,
    pub froms: Vec<NaiveDateTime>,
    pub tos: Vec<NaiveDateTime>,
    pub valids: Vec<bool>,
    pub created_ats: Vec<NaiveDateTime>,
    pub kinds: Vec<CampaignKind>,
}

struct InsertAmmPoolsParams {
    pub campaign_ids: Vec<B256>,
    pub ids: Vec<AmmPoolId>,
    pub dexes: Vec<String>,
    pub amms: Vec<Amm>,
}

struct InsertLiquityV2TargetsParams {
    pub campaign_ids: Vec<B256>,
    pub brands: Vec<String>,
    pub collateral_addresses: Vec<Address>,
}

struct InsertGmxV1TargetsParams {
    pub campaign_ids: Vec<B256>,
    pub brands: Vec<String>,
}

struct InsertAaveV3TargetsParams {
    pub campaign_ids: Vec<B256>,
    pub brands: Vec<String>,
    pub market_addresses: Vec<Address>,
    pub collateral_addresses: Vec<Address>,
}

struct InsertAaveV3BridgeAndSupplyTargetsParams {
    pub campaign_ids: Vec<B256>,
    pub bridge_brands: Vec<String>,
    pub aave_v3_brands: Vec<String>,
    pub aave_v3_market_addresses: Vec<Address>,
    pub aave_v3_collateral_addresses: Vec<Address>,
    pub boosting_factors: Vec<U256>,
}

struct InsertHoldFungibleAssetTargetsParams {
    pub campaign_ids: Vec<B256>,
    pub asset_address: Vec<Address>,
    pub staking_asset_addresses: Vec<Vec<Address>>,
}

struct InsertRewardsParams {
    pub campaign_ids: Vec<B256>,
    pub token_addresses: Vec<Address>,
    pub amounts: Vec<U256>,
}

struct InsertPointsParams {
    pub campaign_ids: Vec<B256>,
    pub amounts: Vec<U256>,
}

struct InsertSpecificationsParams {
    pub campaign_ids: Vec<B256>,
    pub bodies: Vec<Specification>,
}

struct AdvanceIndexingParams {
    pub valid_campaigns: usize,
    pub invalid_campaigns: usize,
    pub campaigns: InsertCampaignsParams,
    pub amm_pools: InsertAmmPoolsParams,
    pub liquity_v2_targets: InsertLiquityV2TargetsParams,
    pub gmx_v1_targets: InsertGmxV1TargetsParams,
    pub aave_v3_targets: InsertAaveV3TargetsParams,
    pub aave_v3_bridge_and_supply_targets: InsertAaveV3BridgeAndSupplyTargetsParams,
    pub hold_fungible_asset_targets: InsertHoldFungibleAssetTargetsParams,
    pub rewards: InsertRewardsParams,
    pub points: InsertPointsParams,
    pub specifications: InsertSpecificationsParams,
}

impl Db {
    pub async fn get_checkpoint_block_number(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<Option<i64>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT block_number FROM checkpoints WHERE chain_type = $1 AND chain_id = $2 AND id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&CAMPAIGNS_CHECKPOINT_ID, Type::INT4),
                ],
            )
            .in_current_span()
            .await?;

        Ok(if let Some(row) = rows.first() {
            Some(row.try_get("block_number")?)
        } else {
            None
        })
    }

    pub async fn advance_indexing(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        checkpoint_block: i64,
        indexing_bundles: Vec<IndexingBundle>,
    ) -> anyhow::Result<(usize, usize)> {
        let params = indexing_bundles.into_iter().fold(
            AdvanceIndexingParams {
                valid_campaigns: 0,
                invalid_campaigns: 0,
                campaigns: InsertCampaignsParams {
                    ids: vec![],
                    froms: vec![],
                    tos: vec![],
                    valids: vec![],
                    created_ats: vec![],
                    kinds: vec![],
                },
                amm_pools: InsertAmmPoolsParams {
                    campaign_ids: vec![],
                    ids: vec![],
                    dexes: vec![],
                    amms: vec![],
                },
                liquity_v2_targets: InsertLiquityV2TargetsParams {
                    brands: vec![],
                    campaign_ids: vec![],
                    collateral_addresses: vec![],
                },
                gmx_v1_targets: InsertGmxV1TargetsParams {
                    campaign_ids: vec![],
                    brands: vec![],
                },
                aave_v3_targets: InsertAaveV3TargetsParams {
                    campaign_ids: vec![],
                    brands: vec![],
                    market_addresses: vec![],
                    collateral_addresses: vec![],
                },
                aave_v3_bridge_and_supply_targets: InsertAaveV3BridgeAndSupplyTargetsParams {
                    campaign_ids: vec![],
                    bridge_brands: vec![],
                    aave_v3_brands: vec![],
                    aave_v3_market_addresses: vec![],
                    aave_v3_collateral_addresses: vec![],
                    boosting_factors: vec![],
                },
                hold_fungible_asset_targets: InsertHoldFungibleAssetTargetsParams {
                    campaign_ids: vec![],
                    asset_address: vec![],
                    staking_asset_addresses: vec![],
                },
                rewards: InsertRewardsParams {
                    campaign_ids: vec![],
                    token_addresses: vec![],
                    amounts: vec![],
                },
                points: InsertPointsParams {
                    campaign_ids: vec![],
                    amounts: vec![],
                },
                specifications: InsertSpecificationsParams {
                    campaign_ids: vec![],
                    bodies: vec![],
                },
            },
            |mut acc, bundle| {
                if bundle.campaign.valid {
                    acc.valid_campaigns += 1;
                } else {
                    acc.invalid_campaigns += 1;
                }

                acc.campaigns.ids.push(bundle.campaign.id);
                acc.campaigns.froms.push(bundle.campaign.from);
                acc.campaigns.tos.push(bundle.campaign.to);
                acc.campaigns.valids.push(bundle.campaign.valid);
                acc.campaigns.created_ats.push(bundle.campaign.created_at);
                acc.campaigns.kinds.push(bundle.campaign.kind);

                if let Some(target) = bundle.target {
                    match target {
                        IndexedTarget::Empty => {
                            // do nothing
                        }
                        IndexedTarget::AmmPoolLiquidity(pool)
                        | IndexedTarget::JumperWhitelistedAmmPoolLiquidity(pool) => {
                            acc.amm_pools.campaign_ids.push(bundle.campaign.id);
                            acc.amm_pools.ids.push(pool.id);
                            acc.amm_pools.dexes.push(pool.dex);
                            acc.amm_pools.amms.push(pool.amm);
                        }
                        IndexedTarget::LiquityV2Debt(target)
                        | IndexedTarget::LiquityV2StabilityPool(target) => {
                            acc.liquity_v2_targets.campaign_ids.push(bundle.campaign.id);
                            acc.liquity_v2_targets.brands.push(target.brand);
                            acc.liquity_v2_targets
                                .collateral_addresses
                                .push(target.collateral_address);
                        }
                        IndexedTarget::GmxV1Liquidity(target) => {
                            acc.gmx_v1_targets.campaign_ids.push(bundle.campaign.id);
                            acc.gmx_v1_targets.brands.push(target.brand);
                        }
                        IndexedTarget::AaveV3Supply(target)
                        | IndexedTarget::AaveV3Borrow(target)
                        | IndexedTarget::AaveV3NetSupply(target) => {
                            acc.aave_v3_targets.campaign_ids.push(bundle.campaign.id);
                            acc.aave_v3_targets.brands.push(target.brand);
                            acc.aave_v3_targets
                                .market_addresses
                                .push(target.market_address);
                            acc.aave_v3_targets
                                .collateral_addresses
                                .push(target.collateral_address);
                        }
                        IndexedTarget::AaveV3BridgeAndSupply(target) => {
                            acc.aave_v3_bridge_and_supply_targets
                                .campaign_ids
                                .push(bundle.campaign.id);
                            acc.aave_v3_bridge_and_supply_targets
                                .bridge_brands
                                .push(target.bridge_brand);
                            acc.aave_v3_bridge_and_supply_targets
                                .aave_v3_brands
                                .push(target.aave_v3_brand);
                            acc.aave_v3_bridge_and_supply_targets
                                .aave_v3_market_addresses
                                .push(target.aave_v3_market_address);
                            acc.aave_v3_bridge_and_supply_targets
                                .aave_v3_collateral_addresses
                                .push(target.aave_v3_collateral_address);
                            acc.aave_v3_bridge_and_supply_targets
                                .boosting_factors
                                .push(target.boosting_factor);
                        }
                        IndexedTarget::HoldFungibleAsset(target) => {
                            acc.hold_fungible_asset_targets
                                .campaign_ids
                                .push(bundle.campaign.id);
                            acc.hold_fungible_asset_targets
                                .asset_address
                                .push(target.asset_address);
                            acc.hold_fungible_asset_targets
                                .staking_asset_addresses
                                .push(target.staking_asset_addresses);
                        }
                    }
                }

                match bundle.distributables {
                    IndexedDistributables::Rewards(rewards) => {
                        for reward in rewards.into_iter() {
                            acc.rewards.campaign_ids.push(bundle.campaign.id);
                            acc.rewards.token_addresses.push(reward.token_address);
                            acc.rewards.amounts.push(reward.amount);
                        }
                    }
                    IndexedDistributables::Points(points) => {
                        acc.points.campaign_ids.push(bundle.campaign.id);
                        acc.points.amounts.push(points);
                    }
                }

                if let Some(specification) = bundle.specification {
                    acc.specifications.campaign_ids.push(bundle.campaign.id);
                    acc.specifications.bodies.push(specification);
                }

                acc
            },
        );

        let mut client = self.0.get().in_current_span().await?;
        let transaction = client.transaction().in_current_span().await?;

        if !params.campaigns.ids.is_empty() {
            transaction
                .execute(
                    "INSERT INTO campaigns(
                        chain_type,
                        chain_id,
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at,
                        kind
                    )
                    SELECT 
                        $1,
                        $2,
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at,
                        kind
                    FROM UNNEST(
                        $3::BYTEA[],
                        $4::TIMESTAMP[],
                        $5::TIMESTAMP[],
                        $6::BOOLEAN[],
                        $7::TIMESTAMP[],
                        $8::INTEGER[]
                    ) AS t(
                        id,
                        \"from\",
                        \"to\",
                        valid,
                        created_at,
                        kind
                    )
                    ON CONFLICT (chain_type, chain_id, id) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.campaigns.ids,
                        &params.campaigns.froms,
                        &params.campaigns.tos,
                        &params.campaigns.valids,
                        &params.campaigns.created_ats,
                        &params.campaigns.kinds,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not insert new campaigns")?;

            if !params.amm_pools.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO amm_pools(
                            chain_type,
                            chain_id,
                            campaign_id,
                            id,
                            dex,
                            amm
                        )
                        SELECT 
                            $1,
                            $2,
                            campaign_id,
                            id,
                            dex,
                            amm
                        FROM UNNEST(
                            $3::BYTEA[],
                            $4::BYTEA[],
                            $5::VARCHAR[],
                            $6::VARCHAR[]
                        ) AS t(
                            campaign_id,
                            id,
                            dex,
                            amm
                        )
                        ON CONFLICT (chain_type, chain_id, campaign_id, id) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.amm_pools.campaign_ids,
                            &params.amm_pools.ids,
                            &params.amm_pools.dexes,
                            &params.amm_pools.amms,
                        ],
                    )
                    .in_current_span()
                    .await
                    .context("Could not insert new AMM pools")?;
            }

            if !params.liquity_v2_targets.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO liquity_v2_targets(chain_type, chain_id, campaign_id, brand, collateral_address)
                        SELECT $1, $2, campaign_id, brand, collateral_address
                        FROM UNNEST($3::BYTEA[], $4::VARCHAR[], $5::BYTEA[])
                        AS t(campaign_id, brand, collateral_address)
                        ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.liquity_v2_targets.campaign_ids,
                            &params.liquity_v2_targets.brands,
                            &params.liquity_v2_targets.collateral_addresses,
                        ],
                    )
                    .in_current_span().await
                    .context("Could not insert new Liquity v2 targets")?;
            }

            if !params.gmx_v1_targets.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO gmx_v1_targets(chain_type, chain_id, campaign_id, brand)
                        SELECT $1, $2, campaign_id, brand
                        FROM UNNEST($3::BYTEA[], $4::VARCHAR[])
                        AS t(campaign_id, brand)
                        ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.gmx_v1_targets.campaign_ids,
                            &params.gmx_v1_targets.brands,
                        ],
                    )
                    .in_current_span()
                    .await
                    .context("Could not insert new GMX v1 targets")?;
            }

            if !params.aave_v3_targets.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO aave_v3_targets(chain_type, chain_id, campaign_id, brand, market_address, collateral_address)
                        SELECT $1, $2, campaign_id, brand, market_address, collateral_address
                        FROM UNNEST($3::BYTEA[], $4::VARCHAR[], $5::BYTEA[], $6::BYTEA[])
                        AS t(campaign_id, brand, market_address, collateral_address)
                        ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.aave_v3_targets.campaign_ids,
                            &params.aave_v3_targets.brands,
                            &params.aave_v3_targets.market_addresses,
                            &params.aave_v3_targets.collateral_addresses,
                        ],
                    )
                    .in_current_span().await
                    .context("Could not insert new Aave v3 targets")?;
            }

            if !params
                .aave_v3_bridge_and_supply_targets
                .campaign_ids
                .is_empty()
            {
                transaction
                    .execute(
                        "INSERT INTO aave_v3_bridge_and_supply_targets(
                            chain_type,
                            chain_id,
                            campaign_id,
                            bridge_brand,
                            aave_v3_brand,
                            aave_v3_market_address,
                            aave_v3_collateral_address,
                            boosting_factor
                        )
                        SELECT
                            $1,
                            $2,
                            campaign_id,
                            bridge_brand,
                            aave_v3_brand,
                            aave_v3_market_address,
                            aave_v3_collateral_address,
                            boosting_factor
                        FROM UNNEST(
                            $3::BYTEA[],
                            $4::VARCHAR[],
                            $5::VARCHAR[],
                            $6::BYTEA[],
                            $7::BYTEA[],
                            $8::NUMERIC[]
                        )
                        AS t(
                            campaign_id,
                            bridge_brand,
                            aave_v3_brand,
                            aave_v3_market_address,
                            aave_v3_collateral_address,
                            boosting_factor
                        )
                        ON CONFLICT (
                            chain_type,
                            chain_id,
                            campaign_id
                        ) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.aave_v3_bridge_and_supply_targets.campaign_ids,
                            &params.aave_v3_bridge_and_supply_targets.bridge_brands,
                            &params.aave_v3_bridge_and_supply_targets.aave_v3_brands,
                            &params
                                .aave_v3_bridge_and_supply_targets
                                .aave_v3_market_addresses,
                            &params
                                .aave_v3_bridge_and_supply_targets
                                .aave_v3_collateral_addresses,
                            &params.aave_v3_bridge_and_supply_targets.boosting_factors,
                        ],
                    )
                    .in_current_span()
                    .await
                    .context("Could not insert new Aave v3 bridge and build targets")?;
            }

            if !params.hold_fungible_asset_targets.campaign_ids.is_empty() {
                transaction
                    .execute(
                        "INSERT INTO hold_fungible_asset_targets(
                            chain_type,
                            chain_id,
                            campaign_id,
                            asset_address,
                            staking_asset_addresses
                        )
                        SELECT $1, $2, UNNEST($3::BYTEA[]), UNNEST($4::BYTEA[]), $5::BYTEA[]
                        ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                        &[
                            &chain_type,
                            &chain_id,
                            &params.hold_fungible_asset_targets.campaign_ids,
                            &params.hold_fungible_asset_targets.asset_address,
                            &params.hold_fungible_asset_targets.staking_asset_addresses,
                        ],
                    )
                    .in_current_span()
                    .await
                    .context("Could not insert new hold fungible asset targets")?;
            }

            transaction
                .execute(
                    "INSERT INTO rewards(
                        chain_type,
                        chain_id,
                        campaign_id,
                        token_address,
                        amount
                    )
                    SELECT 
                        $1,
                        $2,
                        campaign_id,
                        token_address,
                        amount
                    FROM UNNEST(
                        $3::BYTEA[],
                        $4::BYTEA[],
                        $5::NUMERIC[]
                    ) AS t(
                        campaign_id,
                        token_address,
                        amount
                    )
                    ON CONFLICT (chain_type, chain_id, campaign_id, token_address) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.rewards.campaign_ids,
                        &params.rewards.token_addresses,
                        &params.rewards.amounts,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not insert new rewards")?;

            transaction
                .execute(
                    "INSERT INTO points(chain_type, chain_id, campaign_id, amount)
                    SELECT $1, $2, campaign_id, amount
                    FROM UNNEST($3::BYTEA[], $4::NUMERIC[]) AS t(campaign_id, amount)
                    ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.points.campaign_ids,
                        &params.points.amounts,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not insert new points")?;

            transaction
                .execute(
                    "INSERT INTO specifications(
                        chain_type,
                        chain_id,
                        campaign_id,
                        body
                    )
                    SELECT
                        $1,
                        $2,
                        campaign_id,
                        body
                    FROM UNNEST(
                        $3::BYTEA[],
                        $4::JSONB[]
                    ) AS t(
                        campaign_id,
                        body
                    )
                    ON CONFLICT (chain_type, chain_id, campaign_id) DO NOTHING",
                    &[
                        &chain_type,
                        &chain_id,
                        &params.specifications.campaign_ids,
                        &params.specifications.bodies,
                    ],
                )
                .in_current_span()
                .await
                .context("Could not insert new specifications")?;
        }

        transaction
            .execute(
                "INSERT INTO checkpoints(chain_type, chain_id, id, block_number)
                VALUES ($1, $2, $3, $4)
                ON CONFLICT (chain_type, chain_id, id)
                DO UPDATE
                SET block_number = EXCLUDED.block_number",
                &[
                    &chain_type,
                    &chain_id,
                    &CAMPAIGNS_CHECKPOINT_ID,
                    &checkpoint_block,
                ],
            )
            .in_current_span()
            .await
            .context("Could not update checkpoint")?;

        transaction.commit().in_current_span().await?;

        Ok((params.valid_campaigns, params.invalid_campaigns))
    }
}
