use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::Utc;
use metrom_commons::types::{
    aave_v3::{AaveV3BridgeAndSupplyTarget, AaveV3Target},
    address::Address,
    amm_pool_id::AmmPoolId,
    campaign_kind::CampaignKind,
    chain_type::ChainType,
    gmx_v1::GmxV1Target,
    hold_fungible_asset::HoldFungibleAssetTarget,
    liquity_v2::LiquityV2Target,
    specification::{KpiGoal, PriceRange, Weighting},
};
use serde::{Deserialize, Serialize};
use tokio_postgres::{
    Row,
    types::{ToSql, Type},
};
use utoipa::ToSchema;

use crate::db::Db;

#[derive(Serialize, Deserialize, Debug, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignStatus {
    Upcoming,
    Active,
    Expired,
}

pub struct Reward {
    pub address: Address,
    pub amount: U256,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KpiSpecificationWithMeasurement {
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measurement: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, PartialEq, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SpecificationWithKpiMeasurement {
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub whitelist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(value_type = Vec<String>, max_items = 20, pattern = "^0x[a-fA-F0-9]{40}$")]
    pub blacklist: Option<Vec<Address>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_range: Option<PriceRange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weighting: Option<Weighting>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kpi: Option<KpiSpecificationWithMeasurement>,
}

pub enum CampaignDistributables {
    Rewards(Vec<Reward>),
    Points(U256),
}

#[derive(PartialEq, Eq, Hash, Clone)]
pub struct AmmPoolLiquidityTarget {
    pub dex: String,
    pub pool_id: AmmPoolId,
}

pub enum CampaignTarget {
    Empty,
    AmmPoolLiquidity(AmmPoolLiquidityTarget),
    LiquityV2Debt(LiquityV2Target),
    LiquityV2StabilityPool(LiquityV2Target),
    GmxV1Liquidity(GmxV1Target),
    AaveV3Supply(AaveV3Target),
    AaveV3Borrow(AaveV3Target),
    AaveV3NetSupply(AaveV3Target),
    AaveV3BridgeAndSupply(AaveV3BridgeAndSupplyTarget),
    JumperWhitelistedAmmPoolLiquidity(AmmPoolLiquidityTarget),
    HoldFungibleAsset(HoldFungibleAssetTarget),
}

pub struct Campaign {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: B256,
    pub from: i32,
    pub to: i32,
    pub created_at: i32,
    pub updated_at: Option<i32>,
    pub snapshotted_at: Option<i32>,
    pub target: CampaignTarget,
    pub distributables: CampaignDistributables,
    pub specification: Option<SpecificationWithKpiMeasurement>,
}

impl Campaign {
    pub fn ended(&self) -> bool {
        Utc::now().timestamp() >= self.to as i64
    }
}

impl Db {
    pub async fn get_campaigns(
        &self,
        chain_type: Option<ChainType>,
        chain_id: Option<i32>,
        protocol: Option<String>,
        status: Option<CampaignStatus>,
    ) -> anyhow::Result<Vec<Campaign>> {
        // in the following query we explicitly pick null as the kpi measurements as we
        // don't want to compute that when fetching multiple campaigns
        let mut query: String = "
            SELECT 
                c.chain_type,
                c.chain_id,
                c.id,
                EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                c.kind,
                p.id AS pool_id,
                p.dex AS pool_dex,
                l.brand AS lv2t_brand,
                l.collateral_address AS lv2t_collateral_address,
                g.brand AS gv1t_brand,
                a.brand AS av3_brand,
                a.market_address AS av3_market_address,
                a.collateral_address AS av3_collateral_address,
                abs.bridge_brand AS abs_bridge_brand,
                abs.aave_v3_brand AS abs_aave_v3_brand,
                abs.aave_v3_market_address AS abs_aave_v3_market_address,
                abs.aave_v3_collateral_address AS abs_aave_v3_collateral_address,
                abs.boosting_factor AS abs_boosting_factor,
                hft.asset_address AS hft_asset_address,
                hft.staking_asset_addresses AS hft_staking_asset_addresses,
                po.amount AS points,
                r.token_address AS reward_address,
                r.amount AS reward_amount,
                s.body AS specification,
                NULL::DOUBLE PRECISION AS kpi_measurement
            FROM campaigns c
                LEFT JOIN amm_pools p ON p.chain_type = c.chain_type
                    AND p.chain_id = c.chain_id
                    AND c.id = p.campaign_id
                LEFT JOIN liquity_v2_targets l ON c.chain_type = l.chain_type
                    AND c.chain_id = l.chain_id
                    AND c.id = l.campaign_id
                LEFT JOIN gmx_v1_targets g ON c.chain_type = g.chain_type
                    AND c.chain_id = g.chain_id
                    AND c.id = g.campaign_id
                LEFT JOIN aave_v3_targets a ON c.chain_type = a.chain_type
                    AND c.chain_id = a.chain_id
                    AND c.id = a.campaign_id
                LEFT JOIN aave_v3_bridge_and_supply_targets abs ON c.chain_type = abs.chain_type
                    AND c.chain_id = abs.chain_id
                    AND c.id = abs.campaign_id
                LEFT JOIN hold_fungible_asset_targets hft ON c.chain_type = hft.chain_type
                    AND c.chain_id = hft.chain_id
                    AND c.id = hft.campaign_id
                LEFT JOIN rewards r ON r.chain_type = c.chain_type
                    AND r.chain_id = c.chain_id
                    AND c.id = r.campaign_id
                LEFT JOIN points po ON po.chain_type = c.chain_type
                    AND po.chain_id = c.chain_id
                    AND c.id = po.campaign_id
                LEFT JOIN specifications s ON c.chain_type = s.chain_type
                    AND c.chain_id = s.chain_id
                    AND c.id = s.campaign_id
            WHERE c.valid = TRUE"
            .into();

        let mut params: Vec<(&(dyn ToSql + Sync), Type)> = vec![];

        if let Some(chain_type) = chain_type.as_ref() {
            params.push((chain_type, Type::VARCHAR));
            query.push_str(&format!(" AND c.chain_type = ${}", params.len()));
        }

        if let Some(chain_id) = chain_id.as_ref() {
            params.push((chain_id, Type::INT4));
            query.push_str(&format!(" AND c.chain_id = ${}", params.len()));
        }

        if let Some(protocol) = protocol.as_ref() {
            params.push((protocol, Type::VARCHAR));
            query.push_str(&format!(
                " AND COALESCE(p.dex, l.brand, g.brand, a.brand, abs.bridge_brand) = ${}",
                params.len()
            ));
        }

        let now = Utc::now().naive_utc();
        if let Some(status) = status.as_ref() {
            params.push((&now, Type::TIMESTAMP));
            let param_index = params.len();
            query.push_str(&match status {
                CampaignStatus::Upcoming => format!(" AND c.from > ${param_index}"),
                CampaignStatus::Active => {
                    format!(" AND c.from <= ${param_index} AND c.to >= ${param_index}")
                }
                CampaignStatus::Expired => format!(" AND c.to < ${param_index}"),
            });
        }

        let rows = self.0.get().await?.query_typed(&query, &params).await?;

        campaigns_from_rows(rows)
    }

    pub async fn get_campaigns_by_chain_type_chain_id_and_id(
        &self,
        chain_type_chain_id_and_ids: Vec<(ChainType, i32, B256)>,
    ) -> anyhow::Result<Vec<Campaign>> {
        let (chain_types, chain_ids, campaign_ids) = chain_type_chain_id_and_ids.into_iter().fold(
            (vec![], vec![], vec![]),
            |mut acc, (chain_type, chain_id, campaign_id)| {
                acc.0.push(chain_type);
                acc.1.push(chain_id);
                acc.2.push(campaign_id);

                acc
            },
        );

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                // in the following query we explicitly pick null as the kpi measurements as we
                // don't want to compute that when fetching multiple campaigns
                "SELECT 
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                    EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                    EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                    EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                    EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                    c.kind,
                    p.id AS pool_id,
                    p.dex AS pool_dex,
                    l.brand AS lv2t_brand,
                    l.collateral_address AS lv2t_collateral_address,
                    g.brand AS gv1t_brand,
                    a.brand AS av3_brand,
                    a.market_address AS av3_market_address,
                    a.collateral_address AS av3_collateral_address,
                    abs.bridge_brand AS abs_bridge_brand,
                    abs.aave_v3_brand AS abs_aave_v3_brand,
                    abs.aave_v3_market_address AS abs_aave_v3_market_address,
                    abs.aave_v3_collateral_address AS abs_aave_v3_collateral_address,
                    abs.boosting_factor AS abs_boosting_factor,
                    hft.asset_address AS hft_asset_address,
                    hft.staking_asset_addresses AS hft_staking_asset_addresses,
                    po.amount AS points,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount,
                    s.body AS specification,
                    NULL::DOUBLE PRECISION AS kpi_measurement
                FROM campaigns c
                    LEFT JOIN amm_pools p ON p.chain_type = c.chain_type
                        AND p.chain_id = c.chain_id
                        AND c.id = p.campaign_id
                    LEFT JOIN liquity_v2_targets l ON l.chain_type = c.chain_type
                        AND l.chain_id = c.chain_id
                        AND c.id = l.campaign_id
                    LEFT JOIN gmx_v1_targets g ON c.chain_type = g.chain_type
                        AND c.chain_id = g.chain_id
                        AND c.id = g.campaign_id
                    LEFT JOIN aave_v3_targets a ON c.chain_type = a.chain_type
                        AND c.chain_id = a.chain_id
                        AND c.id = a.campaign_id
                    LEFT JOIN aave_v3_bridge_and_supply_targets abs ON c.chain_type = abs.chain_type
                        AND c.chain_id = abs.chain_id
                        AND c.id = abs.campaign_id
                    LEFT JOIN hold_fungible_asset_targets hft ON c.chain_type = hft.chain_type
                        AND c.chain_id = hft.chain_id
                        AND c.id = hft.campaign_id
                    LEFT JOIN rewards r ON r.chain_type = c.chain_type
                        AND r.chain_id = c.chain_id
                        AND c.id = r.campaign_id
                    LEFT JOIN points po ON po.chain_type = c.chain_type
                        AND po.chain_id = c.chain_id
                        AND c.id = po.campaign_id
                    LEFT JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.valid = TRUE
                    AND (c.chain_type, c.chain_id, c.id) IN (
                        SELECT UNNEST($1::VARCHAR[]), UNNEST($2::INTEGER[]), UNNEST($3::BYTEA[])
                    )",
                &[
                    (&chain_types, Type::VARCHAR_ARRAY),
                    (&chain_ids, Type::INT4_ARRAY),
                    (&campaign_ids, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        campaigns_from_rows(rows)
    }

    pub async fn get_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: B256,
    ) -> anyhow::Result<Campaign> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "WITH average_kpi_measurement AS (
                        SELECT AVG(LEAST(percentage, 1)) AS percentage
                        FROM kpi_measurements
                        WHERE chain_type = $1
                            AND chain_id = $2
                            AND campaign_id = $3
                    )
                    SELECT 
                        c.chain_type,
                        c.chain_id,
                        c.id,
                        EXTRACT(EPOCH FROM c.from)::INTEGER AS from,
                        EXTRACT(EPOCH FROM c.to)::INTEGER AS to,
                        EXTRACT(EPOCH FROM c.created_at)::INTEGER AS created_at,
                        EXTRACT(EPOCH FROM c.updated_at)::INTEGER AS updated_at,
                        EXTRACT(EPOCH FROM c.snapshotted_at)::INTEGER AS snapshotted_at,
                        c.kind,
                        p.id AS pool_id,
                        p.dex AS pool_dex,
                        l.brand AS lv2t_brand,
                        l.collateral_address AS lv2t_collateral_address,
                        g.brand AS gv1t_brand,
                        av3t.brand AS av3_brand,
                        av3t.market_address AS av3_market_address,
                        av3t.collateral_address AS av3_collateral_address,
                        abs.bridge_brand AS abs_bridge_brand,
                        abs.aave_v3_brand AS abs_aave_v3_brand,
                        abs.aave_v3_market_address AS abs_aave_v3_market_address,
                        abs.aave_v3_collateral_address AS abs_aave_v3_collateral_address,
                        abs.boosting_factor AS abs_boosting_factor,
                        hft.asset_address AS hft_asset_address,
                        hft.staking_asset_addresses AS hft_staking_asset_addresses,
                        po.amount AS points,
                        r.token_address AS reward_address,
                        r.amount AS reward_amount,
                        s.body AS specification,
                        a.percentage AS kpi_measurement
                    FROM campaigns c
                        LEFT JOIN amm_pools p ON p.chain_type = c.chain_type
                            AND p.chain_id = c.chain_id
                            AND c.id = p.campaign_id
                        LEFT JOIN liquity_v2_targets l ON c.chain_type = l.chain_type
                            AND c.chain_id = l.chain_id
                            AND c.id = l.campaign_id
                        LEFT JOIN gmx_v1_targets g ON c.chain_type = g.chain_type
                            AND c.chain_id = g.chain_id
                            AND c.id = g.campaign_id
                        LEFT JOIN aave_v3_targets av3t ON c.chain_type = av3t.chain_type
                            AND c.chain_id = av3t.chain_id
                            AND c.id = av3t.campaign_id
                        LEFT JOIN aave_v3_bridge_and_supply_targets abs ON c.chain_type = abs.chain_type
                            AND c.chain_id = abs.chain_id
                            AND c.id = abs.campaign_id
                        LEFT JOIN hold_fungible_asset_targets hft ON c.chain_type = hft.chain_type
                            AND c.chain_id = hft.chain_id
                            AND c.id = hft.campaign_id
                        LEFT JOIN rewards r ON r.chain_type = c.chain_type
                            AND r.chain_id = c.chain_id
                            AND c.id = r.campaign_id
                        LEFT JOIN points po ON po.chain_type = c.chain_type
                            AND po.chain_id = c.chain_id
                            AND c.id = po.campaign_id
                        JOIN average_kpi_measurement a ON TRUE
                        LEFT JOIN specifications s ON c.chain_type = s.chain_type
                            AND c.chain_id = s.chain_id
                            AND c.id = s.campaign_id
                    WHERE c.valid = TRUE 
                        AND c.chain_type = $1
                        AND c.chain_id = $2
                        AND c.id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&id, Type::BYTEA),
                ],
            )
            .await?;

        campaigns_from_rows(rows)?
            .into_iter()
            .next()
            .with_context(|| format!("Campaign with id {id} in chain with type {chain_type} and id {chain_id} not found"))
    }
}

pub fn campaigns_from_rows(rows: Vec<Row>) -> anyhow::Result<Vec<Campaign>> {
    let mut campaigns: HashMap<(ChainType, i32, B256), Campaign> = HashMap::new();
    for row in rows.into_iter() {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id = row.try_get("id")?;

        let points: Option<U256> = row.try_get("points")?;

        let reward = if let Some(address) = row.try_get::<_, Option<Address>>("reward_address")? {
            Some(Reward {
                address,
                amount: row.try_get("reward_amount")?,
            })
        } else {
            None
        };

        match campaigns.entry((chain_type, chain_id, id)) {
            Entry::Vacant(entry) => {
                let specification: Option<metrom_commons::types::specification::Specification> =
                    row.try_get("specification")?;
                let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

                let distributables = if let Some(points) = points {
                    CampaignDistributables::Points(points)
                } else if let Some(reward) = reward {
                    CampaignDistributables::Rewards(vec![reward])
                } else {
                    anyhow::bail!("No distributables found for campaign with id {id}");
                };

                let target = match row.try_get("kind")? {
                    CampaignKind::AmmPoolLiquidity => {
                        CampaignTarget::AmmPoolLiquidity(decode_amm_pool_liquidity_target(&row)?)
                    }
                    CampaignKind::LiquityV2Debt => {
                        CampaignTarget::LiquityV2Debt(decode_liquity_v2_target(&row)?)
                    }
                    CampaignKind::LiquityV2StabilityPool => {
                        CampaignTarget::LiquityV2StabilityPool(decode_liquity_v2_target(&row)?)
                    }
                    CampaignKind::GmxV1Liquidity => {
                        CampaignTarget::GmxV1Liquidity(decode_gmx_v1_target(&row)?)
                    }
                    CampaignKind::Test => CampaignTarget::Empty,
                    CampaignKind::AaveV3Supply => {
                        CampaignTarget::AaveV3Supply(decode_aave_v3_target(&row)?)
                    }
                    CampaignKind::AaveV3Borrow => {
                        CampaignTarget::AaveV3Borrow(decode_aave_v3_target(&row)?)
                    }
                    CampaignKind::AaveV3NetSupply => {
                        CampaignTarget::AaveV3NetSupply(decode_aave_v3_target(&row)?)
                    }
                    CampaignKind::AaveV3BridgeAndSupply => {
                        CampaignTarget::AaveV3BridgeAndSupply(AaveV3BridgeAndSupplyTarget {
                            bridge_brand: row.try_get("abs_bridge_brand")?,
                            aave_v3_brand: row.try_get("abs_aave_v3_brand")?,
                            aave_v3_market: row.try_get("abs_aave_v3_market_address")?,
                            aave_v3_collateral: row.try_get("abs_aave_v3_collateral_address")?,
                            boosting_factor: row.try_get("abs_boosting_factor")?,
                        })
                    }
                    CampaignKind::JumperWhitelistedAmmPoolLiquidity => {
                        CampaignTarget::JumperWhitelistedAmmPoolLiquidity(
                            decode_amm_pool_liquidity_target(&row)?,
                        )
                    }
                    CampaignKind::HoldFungibleAsset => {
                        CampaignTarget::HoldFungibleAsset(decode_hold_fungible_asset_target(&row)?)
                    }
                };

                entry.insert(Campaign {
                    chain_type,
                    chain_id,
                    id,
                    from: row.try_get("from")?,
                    to: row.try_get("to")?,
                    created_at: row.try_get("created_at")?,
                    updated_at: row.try_get("updated_at")?,
                    snapshotted_at: row.try_get("snapshotted_at")?,
                    target,
                    distributables,
                    specification: specification.map(|specification| {
                        SpecificationWithKpiMeasurement {
                            blacklist: specification.blacklist,
                            whitelist: specification.whitelist,
                            price_range: specification.price_range,
                            weighting: specification.weighting,
                            kpi: specification
                                .kpi
                                .map(|kpi| KpiSpecificationWithMeasurement {
                                    minimum_payout_percentage: kpi.minimum_payout_percentage,
                                    goal: kpi.goal,
                                    measurement: kpi_measurement,
                                }),
                        }
                    }),
                });
            }
            Entry::Occupied(entry) => {
                // The points table is in a 1:1 relationship with the campaigns table,
                // so if we arrive here it must be that we're dealing with a rewards
                // campaign, as it means that multiple rows for a single campaign id were
                // returned from the database (due to the join with the rewards table).
                // That's why we throw if:
                // 1. No reward was constructed from the now analyzed row
                // 2. The given campaign has a points distributable
                let reward = reward.with_context(|| {
                    format!("A reward was expected for campaign with id {id} but was not found")
                })?;
                match entry.into_mut().distributables {
                    CampaignDistributables::Rewards(ref mut rewards) => rewards.push(reward),
                    CampaignDistributables::Points(_) => anyhow::bail!(
                        "A reward was found for points campaign with id {id}: this is an inconsistent state"
                    ),
                };
            }
        };
    }

    Ok(campaigns.into_values().collect())
}

fn decode_liquity_v2_target(row: &Row) -> Result<LiquityV2Target, tokio_postgres::error::Error> {
    Ok(LiquityV2Target {
        brand: row.try_get("lv2t_brand")?,
        collateral_address: row.try_get("lv2t_collateral_address")?,
    })
}

fn decode_gmx_v1_target(row: &Row) -> Result<GmxV1Target, tokio_postgres::error::Error> {
    Ok(GmxV1Target {
        brand: row.try_get("gv1t_brand")?,
    })
}

fn decode_aave_v3_target(row: &Row) -> Result<AaveV3Target, tokio_postgres::error::Error> {
    Ok(AaveV3Target {
        brand: row.try_get("av3_brand")?,
        market: row.try_get("av3_market_address")?,
        collateral: row.try_get("av3_collateral_address")?,
    })
}

fn decode_amm_pool_liquidity_target(
    row: &Row,
) -> Result<AmmPoolLiquidityTarget, tokio_postgres::error::Error> {
    Ok(AmmPoolLiquidityTarget {
        dex: row.try_get("pool_dex")?,
        pool_id: row.try_get("pool_id")?,
    })
}

fn decode_hold_fungible_asset_target(
    row: &Row,
) -> Result<HoldFungibleAssetTarget, tokio_postgres::error::Error> {
    Ok(HoldFungibleAssetTarget {
        asset_address: row.try_get("hft_asset_address")?,
        staking_asset_addresses: row.try_get("hft_staking_asset_addresses")?,
    })
}
