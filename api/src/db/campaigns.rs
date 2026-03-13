mod points;
mod rewards;

use std::{collections::HashMap, str::FromStr};

use alloy::{
    hex::ToHexExt,
    primitives::{B256, U256},
};
use anyhow::Context;
use chrono::{NaiveDateTime, Utc};
use metrom_commons::types::{
    address::Address,
    amm::Amm,
    amm_pool_id::AmmPoolId,
    campaign_target::{
        AmmPoolLiquidityTarget, CampaignTarget, GmxV1Target, LiquityV2Target, OdysseyTarget,
    },
    chain_type::ChainType,
    specification::{Distribution, FixedDistribution, KpiGoal, PriceRange, Weighting},
};
use serde::{Deserialize, Serialize};
use tokio::try_join;
use tokio_postgres::{
    Row,
    types::{ToSql, Type},
};
use utoipa::ToSchema;

use crate::db::Db;

pub use points::PointCampaignsOrderBy;
pub use rewards::RewardCampaignsOrderBy;

#[derive(Serialize, Deserialize, Debug, ToSchema, PartialEq, Eq, Hash, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum CampaignStatus {
    Upcoming,
    Active,
    Expired,
}

impl FromStr for CampaignStatus {
    type Err = anyhow::Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "upcoming" => Self::Upcoming,
            "active" => Self::Active,
            "expired" => Self::Expired,
            _ => anyhow::bail!("Invalid campaign status value {s}"),
        })
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, ToSchema)]
#[serde(rename_all = "kebab-case")]
pub enum BaseCampaignsOrderBy {
    UsdTvl,
    From,
}

#[derive(Debug, Default, Clone)]
pub struct CampaignFilters {
    pub ids: Option<Vec<B256>>,
    pub chain_types: Option<Vec<ChainType>>,
    pub chain_ids: Option<Vec<i32>>,
    pub protocols: Option<Vec<String>>,
    pub statuses: Option<Vec<CampaignStatus>>,
    pub tvl_range: Option<(f64, f64)>,
}

#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct KpiDistributionWithMeasurement {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub minimum_payout_percentage: Option<f64>,
    pub goal: KpiGoal,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub measurement: Option<f64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "type")]
pub enum AugmentedDistribution {
    Variable,
    Kpi(KpiDistributionWithMeasurement),
    Fixed(FixedDistribution),
}

#[derive(Debug, Clone)]
pub struct Reward {
    pub asset: Address,
    pub amount: U256,
    pub remaining: U256,
    pub usd_price: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Rewards {
    pub daily_usd: Option<f64>,
    pub assets: Vec<Reward>,
}

#[derive(Debug, Clone)]
pub struct FixedPoints {
    pub daily_per_1k: Option<f64>,
    pub amount: U256,
}

#[derive(Debug, Clone)]
pub enum Boosting {
    LiquidityLand { endpoint: String, multiplier: f64 },
}

#[derive(Debug, Clone)]
pub struct DynamicPoints {
    pub daily_per_1k: Option<f64>,
    pub distribution_interval_seconds: Option<i32>,
    pub boosting: Option<Boosting>,
}

#[derive(Debug, Clone)]
pub enum Distributables {
    Rewards(Rewards),
    FixedPoints(FixedPoints),
    DynamicPoints(DynamicPoints),
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TurtleIncentive {
    /// The incentive's id
    pub id: String,
    /// The incentive's name
    pub name: String,
    /// The incentive's icon URL
    pub icon_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    /// The incentive's APR (if any)
    pub apr: Option<f64>,
}

#[derive(Debug, Clone)]
pub enum ExtendedCampaignTarget {
    Base(CampaignTarget),
    AmmPoolNetSwapVolume {
        pool_id: AmmPoolId,
        token_address: Address,
    },
    ChateauNetMint {
        brand: String,
    },
    Turtle {
        product_id: String,
        opportunity_id: String,
        name: String,
        description: String,
        icon_url: String,
        incentives: Vec<TurtleIncentive>,
        performance_fee: Option<f64>,
        management_fee: Option<f64>,
        deposit_fee: Option<f64>,
        withdrawal_fee: Option<f64>,
    },
    YieldSeeker,
}

#[derive(Serialize, Deserialize, Debug, Clone, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AugmentedSpecification {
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
    pub distribution: Option<AugmentedDistribution>,
}

#[derive(Debug, Clone)]
pub struct ItemCampaign {
    pub id: String,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub snapshotted_at: Option<NaiveDateTime>,
    pub distributables: Option<Distributables>,
    pub target: ExtendedCampaignTarget,
    pub apr: Option<f64>,
    pub accounts_incentivized: Option<i32>,
    pub specification: Option<AugmentedSpecification>,
}

#[derive(Debug, Clone)]
pub struct Campaign {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: String,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub snapshotted_at: Option<NaiveDateTime>,
    pub target: ExtendedCampaignTarget,
    pub distributables: Option<Distributables>,
    pub apr: Option<f64>,
    pub usd_tvl: Option<f64>,
    pub accounts_incentivized: Option<i32>,
    pub specification: Option<AugmentedSpecification>,
    pub opportunities_amount: Option<i64>,
    pub has_kpi: Option<bool>,
    pub items: Option<Vec<ItemCampaign>>,
}

#[derive(Debug, Clone)]
pub struct PaginatedCampaigns {
    pub total_items: i64,
    pub campaigns: Vec<Campaign>,
}

#[derive(Debug, Clone, Serialize, ToSchema, Default)]
pub struct CountedCampaigns {
    /// The total amount of campaigns
    pub total: i64,
    /// The active amount of campaigns
    pub active: i64,
}

impl Db {
    pub async fn count_campaigns_by_protocol(
        &self,
        protocol: String,
    ) -> anyhow::Result<HashMap<ChainType, CountedCampaigns>> {
        let metronome_campaigns = self
            .count_metronome_campaigns_by_protocol(protocol.clone())
            .await
            .with_context(|| {
                format!(
                    "Could not count metronome points campaigns for protocol {}",
                    protocol.clone()
                )
            })?;

        let points_distributor_campaigns = self
            .count_points_distributor_campaigns_by_protocol(protocol.clone())
            .await
            .with_context(|| {
                format!(
                    "Could not count point distributor points campaigns for protocol {}",
                    protocol.clone()
                )
            })?;

        let mut out = metronome_campaigns;
        for (chain_type, counts) in points_distributor_campaigns {
            out.entry(chain_type)
                .and_modify(|c| {
                    c.active += counts.active;
                    c.total += counts.total;
                })
                .or_insert(counts);
        }

        Ok(out)
    }

    async fn count_metronome_campaigns_by_protocol(
        &self,
        protocol: String,
    ) -> anyhow::Result<HashMap<ChainType, CountedCampaigns>> {
        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "SELECT
                    c.chain_type,
                    COUNT(*) as total_items,
                    COUNT(*) FILTER (WHERE c.\"from\" <= NOW() AND c.\"to\" >= NOW()) AS active_items
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                WHERE c.valid = TRUE
                    AND COALESCE(t.body->>'dex', t.body->>'brand', t.body->>'bridge_brand') = $1
                GROUP BY c.chain_type",
                &[(&protocol, Type::VARCHAR)],
            )
            .await
            .with_context(|| {
                format!("Could not count Metronome campaigns for protocol {protocol}")
            })?;

        let mut out = HashMap::new();
        for row in rows {
            out.insert(
                row.try_get("chain_type")?,
                CountedCampaigns {
                    total: row.try_get("total_items").unwrap_or(0),
                    active: row.try_get("active_items").unwrap_or(0),
                },
            );
        }

        Ok(out)
    }

    async fn count_points_distributor_campaigns_by_protocol(
        &self,
        protocol: String,
    ) -> anyhow::Result<HashMap<ChainType, CountedCampaigns>> {
        let rows = self
            .points_distributor
            .get()
            .await?
            .query_typed(
                "SELECT
                    chain_type,
                    COUNT(*) as total_items,
                    COUNT(*) FILTER (WHERE c.\"from\" <= NOW() AND c.\"to\" >= NOW()) AS active_items
                FROM campaigns c
                WHERE c.brand = $1
                GROUP BY c.chain_type",
                &[(&protocol, Type::VARCHAR)],
            )
            .await
            .with_context(|| {
                format!("Could not count points distributor campaigns for protocol {protocol}")
            })?;

        let mut out = HashMap::new();
        for row in rows {
            out.insert(
                row.try_get("chain_type")?,
                CountedCampaigns {
                    total: row.try_get("total_items").unwrap_or(0),
                    active: row.try_get("active_items").unwrap_or(0),
                },
            );
        }

        Ok(out)
    }

    pub async fn get_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: String,
    ) -> anyhow::Result<Campaign> {
        if let Some(campaign) = self.get_metronome_campaign_by_id(chain_type, chain_id, id.clone())
            .await
            .with_context(|| format!(
                "Could not fetch campaign with id {} in chain with type {} and id {}, looking in the metronome database",
                id.clone(),
                chain_type,
                chain_id
            ))? {
            Ok(campaign)
        } else {
            self.get_points_distributor_campaign_by_id(chain_type, chain_id, id.clone())
                .await
                .with_context(|| format!(
                    "Could not fetch campaign with id {} in chain with type {} and id {}, looking in the points distributor database",
                    id.clone(),
                    chain_type,
                    chain_id
                ))?
                .with_context(|| format!(
                    "Campaign with id {} in chain with type {} and id {} not found",
                    id.clone(),
                    chain_type,
                    chain_id
                ))
        }
    }

    async fn get_metronome_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: String,
    ) -> anyhow::Result<Option<Campaign>> {
        let id: B256 = match id.parse() {
            Ok(id) => id,
            Err(_) => return Ok(None),
        };

        let connection = self.metronome.get().await?;

        let params: Vec<(&(dyn ToSql + Sync), Type)> = vec![
            (&chain_type, Type::VARCHAR),
            (&chain_id, Type::INT4),
            (&id, Type::BYTEA),
        ];

        let (grouped_campaign_rows, single_campaigns_rows) = try_join!(
            connection.query_typed(
                "WITH group_key_of_campaign AS (
                    SELECT group_key
                    FROM campaign_targets
                    WHERE chain_type = $1
                        AND chain_id = $2
                        AND campaign_id = $3
                ),
                grouped_campaign AS (
                    SELECT
                        c.chain_type,
                        c.chain_id,
                        t.group_key,
                        MIN(c.id) AS id,
                        MIN(c.\"from\") AS \"from\",
                        MAX(c.\"to\") AS \"to\",
                        MIN(c.created_at) AS created_at,
                        MIN(c.updated_at) AS updated_at,
                        MIN(c.snapshotted_at) AS snapshotted_at,
                        CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE SUM(lad_rewards.apr) FILTER (WHERE c.\"to\" >= NOW()) END AS apr,
                        CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE SUM(lad_rewards.daily_usd_rewards) FILTER (WHERE c.\"to\" >= NOW()) END AS daily_usd_rewards,
                        CASE WHEN MAX(c.\"to\") < NOW() THEN NULL ELSE lad_tvl.usd_tvl END AS usd_tvl,
                        COUNT(DISTINCT c.id) FILTER (WHERE c.\"to\" >= NOW()) AS opportunities_amount,
                        BOOL_OR(s.body->'distribution'->>'type' = 'kpi') AS has_kpi
                    FROM campaigns c
                        JOIN campaign_targets t ON c.chain_type = t.chain_type
                            AND c.chain_id = t.chain_id
                            AND c.id = t.campaign_id
                        JOIN group_key_of_campaign gkoc ON t.group_key = gkoc.group_key
                        LEFT JOIN LATERAL (
                            SELECT ad.apr, ad.daily_usd_rewards
                                FROM api_data ad
                            WHERE ad.chain_type = c.chain_type
                                AND ad.chain_id = c.chain_id
                                AND ad.campaign_id = c.id
                                AND c.\"to\" < NOW()
                            ORDER BY ad.inserted_at DESC
                            LIMIT 1
                        ) lad_rewards ON TRUE
                        LEFT JOIN LATERAL (
                            SELECT ad.usd_tvl
                                FROM api_data ad JOIN campaign_targets ct ON ad.chain_type = ct.chain_type
                                    AND ad.chain_id = ct.chain_id
                                    AND ad.campaign_id = ct.campaign_id
                            WHERE ct.group_key = t.group_key
                            ORDER BY ad.inserted_at DESC
                            LIMIT 1
                        ) lad_tvl ON TRUE
                        LEFT JOIN specifications s ON s.chain_type = c.chain_type
                            AND s.chain_id = c.chain_id
                            AND s.campaign_id = c.id
                    WHERE c.chain_type = $1
                        AND c.chain_id = $2
                        AND c.valid = TRUE
                    GROUP BY
                        c.chain_type,
                        c.chain_id,
                        t.group_key,
                        lad_tvl.usd_tvl
                )
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    c.created_at,
                    c.updated_at,
                    c.snapshotted_at,
                    c.group_key AS \"target\",
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    d.remaining AS distributable_remaining,
                    ldup.usd_price AS distributable_usd_price,
                    c.apr,
                    c.usd_tvl,
                    c.daily_usd_rewards,
                    c.opportunities_amount,
                    c.has_kpi,
                    NULL::DOUBLE PRECISION AS daily_points_per_1k,
                    NULL::DOUBLE PRECISION AS kpi_measurement,
                    NULL::INT AS distinct_accounts_with_claims,
                    NULL::JSONB AS specification
                FROM grouped_campaign c
                    LEFT JOIN LATERAL (
                        SELECT
                            d.chain_type,
                            d.chain_id,
                            d.asset,
                            SUM(d.amount) AS amount,
                            SUM(d.remaining) AS remaining
                        FROM distributables d
                            JOIN campaign_targets ct ON d.chain_type = ct.chain_type
                                AND d.chain_id = ct.chain_id
                                AND d.campaign_id = ct.campaign_id
                        WHERE ct.group_key = c.group_key
                        GROUP BY
                            d.chain_type,
                            d.chain_id,
                            d.asset
                    ) d ON TRUE
                    LEFT JOIN LATERAL (
                        SELECT usd_price
                        FROM distributable_usd_prices dup
                        JOIN campaign_targets ct
                            ON dup.chain_type = ct.chain_type
                            AND dup.chain_id = ct.chain_id
                            AND dup.campaign_id = ct.campaign_id
                        WHERE ct.group_key = c.group_key
                            AND dup.asset = d.asset
                        ORDER BY inserted_at DESC
                        LIMIT 1
                    ) ldup ON TRUE",
                &params,
            ),
            connection.query_typed(
                "WITH group_key_of_campaign AS (
                    SELECT group_key
                    FROM campaign_targets
                    WHERE chain_type = $1
                        AND chain_id = $2
                        AND campaign_id = $3
                ),
                campaigns_group AS (
                    SELECT c.*, t.body AS \"target\"
                    FROM campaigns c
                        JOIN campaign_targets t ON c.chain_type = t.chain_type
                            AND c.chain_id = t.chain_id
                            AND c.id = t.campaign_id
                        JOIN group_key_of_campaign gkoc ON t.group_key = gkoc.group_key
                    WHERE c.chain_type = $1
                        AND c.chain_id = $2
                        AND c.valid = TRUE
                )
                SELECT
                    c.id,
                    c.\"from\",
                    c.\"to\",
                    c.created_at,
                    c.updated_at,
                    c.snapshotted_at,
                    c.\"target\",
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    d.remaining AS distributable_remaining,
                    ldup.usd_price AS distributable_usd_price,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.apr END AS apr,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.daily_usd_rewards END AS daily_usd_rewards,
                    s.body AS specification,
                    kpi.percentage AS kpi_measurement,
                    dawc.count AS distinct_accounts_with_claims
                FROM campaigns_group c
                    JOIN distributables d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    LEFT JOIN LATERAL (
                        SELECT ad.apr, ad.daily_usd_rewards
                        FROM api_data ad
                            JOIN campaign_targets ct ON ad.chain_type = ct.chain_type
                                AND ad.chain_id = ct.chain_id
                                AND ad.campaign_id = ct.campaign_id
                        WHERE ct.group_key = c.\"target\"
                        ORDER BY ad.inserted_at DESC
                        LIMIT 1
                    ) lad ON TRUE
                    LEFT JOIN LATERAL (
                        SELECT usd_price
                        FROM distributable_usd_prices dup
                        WHERE dup.chain_type = d.chain_type
                            AND dup.chain_id = d.chain_id
                            AND dup.campaign_id = d.campaign_id
                            AND dup.asset = d.asset
                        ORDER BY inserted_at DESC
                        LIMIT 1
                    ) ldup ON TRUE
                    LEFT JOIN specifications s ON s.chain_type = c.chain_type
                        AND s.chain_id = c.chain_id
                        AND s.campaign_id = c.id
                    LEFT JOIN (
                        SELECT
                            km.campaign_id,
                            AVG(LEAST(km.percentage, 1)) AS percentage
                        FROM kpi_measurements km
                            JOIN campaigns_group cg ON cg.id = km.campaign_id
                        WHERE km.chain_type = $1
                            AND km.chain_id = $2
                        GROUP BY km.campaign_id
                    ) kpi ON kpi.campaign_id = c.id
                    LEFT JOIN (
                        SELECT
                            c.campaign_id,
                            COUNT(DISTINCT c.account)::INT AS count
                        FROM claims c
                            JOIN campaigns_group cg ON cg.id = c.campaign_id
                        WHERE c.chain_type = $1
                            AND c.chain_id = $2
                            AND c.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND c.account != '\\x0000000000000000000000000000000000000000000000000000000000000000'::BYTEA
                        GROUP BY c.campaign_id
                    ) dawc ON dawc.campaign_id = c.id
                ORDER BY
                    CASE
                        WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN 1
                        WHEN c.\"from\" > NOW() THEN 2
                        ELSE 3
                    END ASC,
                    CASE WHEN c.\"from\" <= NOW() AND c.\"to\" >= NOW() THEN lad.apr END DESC NULLS LAST,
                    CASE WHEN c.\"from\" > NOW() THEN c.\"from\" END ASC NULLS LAST,
                    CASE WHEN c.\"to\" < NOW() THEN c.\"to\" END DESC NULLS LAST,
                    c.id DESC",
                &params,
            )
        )?;

        if grouped_campaign_rows.is_empty() {
            return Ok(None);
        }

        let mut grouped_campaign = sorted_metronome_campaigns_from_rows(grouped_campaign_rows)?
            .into_iter()
            .next()
            .unwrap();
        let single_campaigns = sorted_metronome_item_campaigns_from_rows(single_campaigns_rows)?;

        if single_campaigns.len() == 1 {
            return Ok(Some(grouped_campaign));
        }

        grouped_campaign.items = Some(single_campaigns);

        Ok(Some(grouped_campaign))
    }

    async fn get_points_distributor_campaign_by_id(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        id: String,
    ) -> anyhow::Result<Option<Campaign>> {
        let id: i32 = id.parse().with_context(|| {
            format!("Could not decode {id} to a points distributor campaign id")
        })?;

        let rows = self
            .points_distributor
            .get()
            .await?
            .query_typed(
                "WITH latest_api_datas AS (
                    SELECT DISTINCT ON (chain_type, chain_id, campaign_id)
                        chain_type,
                        chain_id,
                        campaign_id,
                        usd_tvl
                    FROM api_datas
                    ORDER BY chain_type, chain_id, campaign_id, inserted_at DESC
                )
                SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.brand,
                    c.\"from\",
                    c.\"to\",
                    c.updated_at,
                    c.interval_seconds,
                    c.multiplier,
                    CASE WHEN c.\"to\" < NOW() THEN NULL ELSE lad.usd_tvl END AS usd_tvl,
                    CASE
                        WHEN c.\"to\" < NOW() THEN NULL
                        ELSE (86400.0 / c.interval_seconds * c.multiplier * 1000.0)
                    END AS daily_points_per_1k,
                    llc.endpoint AS llc_endpoint,
                    llc.multiplier AS llc_multiplier,
                    alt.dex AS alt_dex,
                    alt.amm AS alt_amm,
                    alt.pool_id AS alt_pool_id,
                    alt.weight_target_token AS alt_weight_target_token,
                    alt.weight_target_token0 AS alt_weight_target_token0,
                    alt.price_range_from AS alt_price_from,
                    alt.price_range_to AS alt_price_to,
                    ansvt.pool_id AS ansvt_pool_id,
                    ansvt.token_address AS ansvt_token_address,
                    gv1lt.brand AS gv1lt_brand,
                    lv2dt.collateral_address AS lv2dt_collateral_address,
                    lv2st.collateral_address AS lv2st_collateral_address,
                    ot.brand AS ot_brand,
                    ot.strategy_id AS ot_strategy_id,
                    ot.asset AS ot_asset,
                    ct.brand AS ct_brand
                FROM campaigns c
                    LEFT JOIN liquidity_land_configs llc ON c.chain_type = llc.chain_type
                        AND c.chain_id = llc.chain_id
                        AND c.brand = llc.brand
                    LEFT JOIN amm_pool_liquidity_targets alt ON c.chain_type = alt.chain_type
                        AND c.chain_id = alt.chain_id
                        AND c.id = alt.campaign_id
                    LEFT JOIN amm_pool_net_swap_volume_targets ansvt ON c.chain_type = ansvt.chain_type
                        AND c.chain_id = ansvt.chain_id
                        AND c.id = ansvt.campaign_id
                    LEFT JOIN gmx_v1_liquidity_targets gv1lt ON c.chain_type = gv1lt.chain_type
                        AND c.chain_id = gv1lt.chain_id
                        AND c.id = gv1lt.campaign_id
                    LEFT JOIN liquity_v2_debt_targets lv2dt ON c.chain_type = lv2dt.chain_type
                        AND c.chain_id = lv2dt.chain_id
                        AND c.id = lv2dt.campaign_id
                    LEFT JOIN liquity_v2_stability_pool_targets lv2st ON c.chain_type = lv2st.chain_type
                        AND c.chain_id = lv2st.chain_id
                        AND c.id = lv2st.campaign_id
                    LEFT JOIN latest_api_datas lad ON c.chain_type = lad.chain_type
                        AND c.chain_id = lad.chain_id
                        AND c.id = lad.campaign_id
                    LEFT JOIN odyssey_targets ot ON c.chain_type = ot.chain_type
                        AND c.chain_id = ot.chain_id
                        AND c.id = ot.campaign_id
                    LEFT JOIN chateau_targets ct ON c.chain_type = ct.chain_type
                        AND c.chain_id = ct.chain_id
                        AND c.id = ct.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.id = $3",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&id, Type::INT4),
                ],
            )
            .await?;

        Ok(sorted_points_distributor_campaigns_from_rows(rows)?
            .into_iter()
            .next())
    }
}

pub fn sorted_metronome_campaigns_from_rows(rows: Vec<Row>) -> anyhow::Result<Vec<Campaign>> {
    let now = Utc::now().naive_utc();
    let mut campaigns: Vec<Campaign> = vec![];

    for row in rows {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id: B256 = row.try_get("id")?;
        let id = id.encode_hex_with_prefix();
        let to: NaiveDateTime = row.try_get("to")?;
        let campaign_ended = now >= to;

        let is_new = campaigns
            .last()
            .map(|last| last.chain_type != chain_type || last.chain_id != chain_id || last.id != id)
            .unwrap_or(true);

        if is_new {
            let asset: Address = row.try_get("distributable_asset")?;
            let distributables = if !asset.is_zero() {
                Some(Distributables::Rewards(Rewards {
                    daily_usd: row.try_get("daily_usd_rewards")?,
                    assets: vec![Reward {
                        asset,
                        amount: row.try_get("distributable_amount")?,
                        remaining: if campaign_ended {
                            U256::ZERO
                        } else {
                            row.try_get("distributable_remaining")?
                        },
                        usd_price: row.try_get("distributable_usd_price")?,
                    }],
                }))
            } else if let Some(amount) = row.try_get("distributable_amount")? {
                let daily_per_1k: Option<f64> = row.try_get("daily_points_per_1k")?;
                Some(Distributables::FixedPoints(FixedPoints {
                    daily_per_1k: daily_per_1k.map(|value| value.round()), // round to nearest integer
                    amount,
                }))
            } else {
                anyhow::bail!(
                    "Invalid distributable configuration encountered for campaign with id {id} in chain with type {chain_type} and id {chain_id}"
                );
            };

            let target: CampaignTarget = row.try_get("target")?;

            let specification: Option<metrom_commons::types::specification::Specification> =
                row.try_get("specification")?;

            let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

            campaigns.push(Campaign {
                chain_type,
                chain_id,
                id,
                from: row.try_get("from")?,
                to,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
                snapshotted_at: row.try_get("snapshotted_at")?,
                target: ExtendedCampaignTarget::Base(target),
                distributables,
                apr: row.try_get("apr")?,
                usd_tvl: row.try_get("usd_tvl")?,
                specification: specification.map(|specification| AugmentedSpecification {
                    blacklist: specification.blacklist,
                    whitelist: specification.whitelist,
                    price_range: specification.price_range,
                    weighting: specification.weighting,
                    distribution: specification.distribution.map(
                        |distribution| match distribution {
                            Distribution::Variable => AugmentedDistribution::Variable,
                            Distribution::Kpi(kpi) => {
                                AugmentedDistribution::Kpi(KpiDistributionWithMeasurement {
                                    minimum_payout_percentage: kpi.minimum_payout_percentage,
                                    goal: kpi.goal,
                                    measurement: kpi_measurement,
                                })
                            }
                            Distribution::Fixed(fixed) => AugmentedDistribution::Fixed(fixed),
                        },
                    ),
                }),
                accounts_incentivized: row.try_get("distinct_accounts_with_claims")?,
                opportunities_amount: row.try_get("opportunities_amount")?,
                has_kpi: row.try_get("has_kpi")?,
                items: None,
            });
        } else {
            // The points table is in a 1:1 relationship with the campaigns table,
            // so if we arrive here it must be that we're dealing with a rewards
            // campaign, as it means that multiple rows for a single campaign id were
            // returned from the database (due to the join with the distributables table).
            // That's why we throw if an address is present in the distributable, as that
            // indicates a rewards distributable, which we don't expect here.
            if let Some(Distributables::Rewards(ref mut rewards)) =
                campaigns.last_mut().unwrap().distributables
            {
                rewards.assets.push(Reward {
                    asset: row.try_get("distributable_asset")?,
                    amount: row.try_get("distributable_amount")?,
                    remaining: if campaign_ended {
                        U256::ZERO
                    } else {
                        row.try_get("distributable_remaining")?
                    },
                    usd_price: row.try_get("distributable_usd_price")?,
                });
            } else {
                anyhow::bail!("Multiple rows returned for points campaign with id {id}");
            };
        }
    }

    Ok(campaigns)
}

pub fn sorted_metronome_item_campaigns_from_rows(
    rows: Vec<Row>,
) -> anyhow::Result<Vec<ItemCampaign>> {
    let now = Utc::now().naive_utc();
    let mut campaigns: Vec<ItemCampaign> = vec![];

    for row in rows {
        let id: B256 = row.try_get("id")?;
        let id = id.encode_hex_with_prefix();
        let to: NaiveDateTime = row.try_get("to")?;
        let campaign_ended = now >= to;

        let is_new = campaigns.last().map(|last| last.id != id).unwrap_or(true);

        if is_new {
            let distributables = Some(Distributables::Rewards(Rewards {
                daily_usd: row.try_get("daily_usd_rewards")?,
                assets: vec![Reward {
                    asset: row.try_get("distributable_asset")?,
                    amount: row.try_get("distributable_amount")?,
                    remaining: if campaign_ended {
                        U256::ZERO
                    } else {
                        row.try_get("distributable_remaining")?
                    },
                    usd_price: row.try_get("distributable_usd_price")?,
                }],
            }));

            let specification: Option<metrom_commons::types::specification::Specification> =
                row.try_get("specification")?;

            let kpi_measurement: Option<f64> = row.try_get("kpi_measurement")?;

            campaigns.push(ItemCampaign {
                id,
                from: row.try_get("from")?,
                to,
                created_at: row.try_get("created_at")?,
                updated_at: row.try_get("updated_at")?,
                snapshotted_at: row.try_get("snapshotted_at")?,
                distributables,
                target: ExtendedCampaignTarget::Base(row.try_get("target")?),
                apr: row.try_get("apr")?,
                specification: specification.map(|specification| AugmentedSpecification {
                    blacklist: specification.blacklist,
                    whitelist: specification.whitelist,
                    price_range: specification.price_range,
                    weighting: specification.weighting,
                    distribution: specification.distribution.map(
                        |distribution| match distribution {
                            Distribution::Variable => AugmentedDistribution::Variable,
                            Distribution::Kpi(kpi) => {
                                AugmentedDistribution::Kpi(KpiDistributionWithMeasurement {
                                    minimum_payout_percentage: kpi.minimum_payout_percentage,
                                    goal: kpi.goal,
                                    measurement: kpi_measurement,
                                })
                            }
                            Distribution::Fixed(fixed) => AugmentedDistribution::Fixed(fixed),
                        },
                    ),
                }),
                accounts_incentivized: row.try_get("distinct_accounts_with_claims")?,
            });
        } else {
            // The points table is in a 1:1 relationship with the campaigns table,
            // so if we arrive here it must be that we're dealing with a rewards
            // campaign, as it means that multiple rows for a single campaign id were
            // returned from the database (due to the join with the distributables table).
            // That's why we throw if an address is present in the distributable, as that
            // indicates a rewards distributable, which we don't expect here.
            if let Some(Distributables::Rewards(ref mut rewards)) =
                campaigns.last_mut().unwrap().distributables
            {
                rewards.assets.push(Reward {
                    asset: row.try_get("distributable_asset")?,
                    amount: row.try_get("distributable_amount")?,
                    remaining: if campaign_ended {
                        U256::ZERO
                    } else {
                        row.try_get("distributable_remaining")?
                    },
                    usd_price: row.try_get("distributable_usd_price")?,
                });
            } else {
                anyhow::bail!("Multiple rows returned for points campaign with id {id}");
            };
        }
    }

    Ok(campaigns)
}

pub fn sorted_points_distributor_campaigns_from_rows(
    rows: Vec<Row>,
) -> anyhow::Result<Vec<Campaign>> {
    let mut campaigns: Vec<Campaign> = vec![];

    for row in rows.into_iter() {
        let chain_type: ChainType = row.try_get("chain_type")?;
        let chain_id: i32 = row.try_get("chain_id")?;
        let id: i32 = row.try_get("id")?;
        let brand: String = row.try_get("brand")?;

        let (target, specification): (
            ExtendedCampaignTarget,
            Option<metrom_commons::types::specification::Specification>,
        ) = if let Some(amm) = row.try_get::<_, Option<Amm>>("alt_amm")? {
            let price_from: Option<i32> = row.try_get("alt_price_from")?;
            let price_to: Option<i32> = row.try_get("alt_price_to")?;
            let price_range = price_from
                .zip(price_to)
                .map(|(from, to)| PriceRange { from, to });

            let weight_target_token_0: Option<bool> = row.try_get("alt_weight_target_token0")?;
            let weighting = weight_target_token_0.map(|token_0| Weighting {
                token0: if token_0 { 1_000_000 } else { 0 },
                token1: if token_0 { 0 } else { 1_000_000 },
                liquidity: 0,
            });

            (
                ExtendedCampaignTarget::Base(CampaignTarget::AmmPoolLiquidity(
                    AmmPoolLiquidityTarget {
                        amm,
                        dex: row.try_get("alt_dex")?,
                        pool: row.try_get("alt_pool_id")?,
                        sqrt_price_x96: None,
                        tick: None,
                    },
                )),
                if price_range.is_some() || weighting.is_some() {
                    Some(metrom_commons::types::specification::Specification {
                        price_range,
                        weighting,
                        ..Default::default()
                    })
                } else {
                    None
                },
            )
        } else if let Some(brand) = row.try_get::<_, Option<String>>("gv1lt_brand")? {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::GmxV1Liquidity(GmxV1Target { brand })),
                None,
            )
        } else if let Some(collateral) =
            row.try_get::<_, Option<Address>>("lv2dt_collateral_address")?
        {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::LiquityV2Debt(LiquityV2Target {
                    brand,
                    collateral,
                })),
                None,
            )
        } else if let Some(collateral) =
            row.try_get::<_, Option<Address>>("lv2st_collateral_address")?
        {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::LiquityV2StabilityPool(
                    LiquityV2Target { brand, collateral },
                )),
                None,
            )
        } else if let Some(pool_id) = row.try_get("ansvt_pool_id")? {
            (
                ExtendedCampaignTarget::AmmPoolNetSwapVolume {
                    pool_id,
                    token_address: row.try_get("ansvt_token_address")?,
                },
                None,
            )
        } else if let Some(brand) = row.try_get("ot_brand")? {
            (
                ExtendedCampaignTarget::Base(CampaignTarget::Odyssey(OdysseyTarget {
                    brand,
                    strategy_id: row.try_get("ot_strategy_id")?,
                    asset: row.try_get("ot_asset")?,
                })),
                None,
            )
        } else if let Some(brand) = row.try_get("ct_brand")? {
            (ExtendedCampaignTarget::ChateauNetMint { brand }, None)
        } else {
            anyhow::bail!(
                "Could not decode target for points distributor campaign with id {id} in chain with type {chain_type} and id {chain_id}"
            )
        };

        let daily_per_1k: Option<f64> = row.try_get("daily_points_per_1k")?;

        let boosting = if let Some(endpoint) = row.try_get::<_, Option<String>>("llc_endpoint")? {
            Some(Boosting::LiquidityLand {
                endpoint,
                multiplier: row.try_get("llc_multiplier")?,
            })
        } else {
            None
        };

        campaigns.push(Campaign {
            chain_type,
            chain_id,
            id: id.to_string(),
            from: row.try_get("from")?,
            to: row.try_get("to")?,
            created_at: row.try_get("from")?,
            updated_at: row.try_get("updated_at")?,
            snapshotted_at: None,
            target,
            distributables: Some(Distributables::DynamicPoints(DynamicPoints {
                daily_per_1k: daily_per_1k.map(|value| value.round()),
                distribution_interval_seconds: row.try_get("interval_seconds")?,
                boosting,
            })),
            apr: None,
            usd_tvl: row.try_get("usd_tvl")?,
            specification: specification.map(|specification| AugmentedSpecification {
                blacklist: specification.blacklist,
                whitelist: specification.whitelist,
                price_range: specification.price_range,
                weighting: specification.weighting,
                distribution: specification
                    .distribution
                    .map(|distribution| match distribution {
                        Distribution::Variable => AugmentedDistribution::Variable,
                        Distribution::Kpi(kpi) => {
                            AugmentedDistribution::Kpi(KpiDistributionWithMeasurement {
                                minimum_payout_percentage: kpi.minimum_payout_percentage,
                                goal: kpi.goal,
                                measurement: None,
                            })
                        }
                        Distribution::Fixed(fixed) => AugmentedDistribution::Fixed(fixed),
                    }),
            }),
            accounts_incentivized: None,
            opportunities_amount: None,
            has_kpi: None,
            items: None,
        });
    }

    Ok(campaigns)
}
