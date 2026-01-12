use std::collections::HashMap;

use chrono::NaiveDateTime;
use metrom_commons::{
    db::{self, DbConnectError},
    types::{address::Address, amm_pool_id::AmmPoolId},
};
use serde::Serialize;
use tokio_postgres::types::Type;
use utoipa::ToSchema;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "kebab-case")]
#[serde(tag = "source")]
pub enum PointsSource {
    #[serde(rename_all = "camelCase")]
    LiquityV2Debt { collateral_address: Address },
    #[serde(rename_all = "camelCase")]
    LiquityV2StabilityPool { collateral_address: Address },
    #[serde(rename_all = "camelCase")]
    AmmPoolLiquidity { pool_id: AmmPoolId },
    #[serde(rename_all = "camelCase")]
    AmmPoolNetSwapVolume { token_address: Address },
    #[serde(rename_all = "camelCase")]
    GmxV1Liquidity { brand: String },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PointsBreakdown {
    pub amount: f64,
    #[serde(flatten)]
    pub source: PointsSource,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LeaderboardItem {
    pub account: Address,
    pub weight: f64,
    pub position: i64,
    pub distributed: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Leaderboard {
    pub items: Vec<LeaderboardItem>,
    pub total_items: usize,
}

pub struct Db(deadpool_postgres::Pool);

impl Db {
    pub async fn connect(
        connection_string: String,
        ca_certificate_path: Option<String>,
    ) -> Result<Self, DbConnectError> {
        Ok(Self(
            db::connect(connection_string, ca_certificate_path, 5).await?,
        ))
    }

    pub async fn get_user_distribution_breakdown(
        &self,
        brand: String,
        user: Address,
    ) -> anyhow::Result<Vec<PointsBreakdown>> {
        let rows = self.0
            .get()
            .await
            ?
            .query_typed(
                "SELECT
                    SUM(amount) AS points,
                    lv2dt.collateral_address AS liquity_v2_debt_collateral_address,
                    lv2st.collateral_address AS liquity_v2_stability_pool_collateral_address,
                    alt.pool_id AS amm_pool_id,
                    ansvt.token_address AS amm_pool_net_swap_volume_token_address,
                    gv1lt.brand AS gmx_v1_liquidity_target_brand
                FROM campaigns c
                    JOIN distributions d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    LEFT JOIN liquity_v2_debt_targets lv2dt ON c.chain_type = lv2dt.chain_type
                        AND c.chain_id = lv2dt.chain_id
                        AND c.id = lv2dt.campaign_id
                    LEFT JOIN liquity_v2_stability_pool_targets lv2st ON c.chain_type = lv2st.chain_type
                        AND c.chain_id = lv2st.chain_id
                        AND c.id = lv2st.campaign_id
                    LEFT JOIN amm_pool_liquidity_targets alt ON c.chain_type = alt.chain_type
                        AND c.chain_id = alt.chain_id
                        AND c.id = alt.campaign_id
                    LEFT JOIN amm_pool_net_swap_volume_targets ansvt ON c.chain_type = ansvt.chain_type
                        AND c.chain_id = ansvt.chain_id
                        AND c.id = ansvt.campaign_id
                    LEFT JOIN gmx_v1_liquidity_targets gv1lt ON c.chain_type = gv1lt.chain_type
                        AND c.chain_id = gv1lt.chain_id
                        AND c.id = gv1lt.campaign_id
                    LEFT JOIN blacklists b ON c.chain_type = b.chain_type
                        AND c.chain_id = b.chain_id
                        AND c.id = b.campaign_id
                WHERE c.brand = $1
                    AND d.account = $2
                    AND (b.items IS NULL OR NOT (d.account = ANY(b.items)))
                GROUP BY
                    lv2dt.collateral_address,
                    lv2st.collateral_address,
                    alt.pool_id,
                    ansvt.token_address,
                    gv1lt.brand",
                &[(&brand, Type::VARCHAR), (&user, Type::BYTEA)],
            )
            .await
            ?;

        let mut breakdowns = vec![];
        for row in rows {
            let source = if let Some(address) =
                row.try_get::<_, Option<Address>>("liquity_v2_debt_collateral_address")?
            {
                PointsSource::LiquityV2Debt {
                    collateral_address: address,
                }
            } else if let Some(address) =
                row.try_get::<_, Option<Address>>("liquity_v2_stability_pool_collateral_address")?
            {
                PointsSource::LiquityV2StabilityPool {
                    collateral_address: address,
                }
            } else if let Some(pool_id) = row.try_get::<_, Option<AmmPoolId>>("amm_pool_id")? {
                PointsSource::AmmPoolLiquidity { pool_id }
            } else if let Some(token_address) =
                row.try_get::<_, Option<Address>>("amm_pool_net_swap_volume_token_address")?
            {
                PointsSource::AmmPoolNetSwapVolume { token_address }
            } else if let Some(brand) =
                row.try_get::<_, Option<String>>("gmx_v1_liquidity_target_brand")?
            {
                PointsSource::GmxV1Liquidity { brand }
            } else {
                anyhow::bail!("No source available ");
            };

            breakdowns.push(PointsBreakdown {
                amount: row.try_get("points")?,
                source,
            })
        }

        Ok(breakdowns)
    }

    pub async fn get_campaign_distributions(
        &self,
        brand: String,
        ids: &[i32],
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT d.account, SUM(d.amount) AS points
                FROM campaigns c
                    JOIN distributions d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    LEFT JOIN blacklists b ON c.chain_type = b.chain_type
                        AND c.chain_id = b.chain_id
                        AND c.id = b.campaign_id
                WHERE c.brand = $1
                    AND c.id IN (SELECT UNNEST($2::INTEGER[]))
                    AND (b.items IS NULL OR NOT (d.account = ANY(b.items)))
                GROUP BY d.account",
                &[(&brand, Type::VARCHAR), (&ids, Type::INT4_ARRAY)],
            )
            .await?;

        let mut distributions: HashMap<Address, f64> = HashMap::new();
        for row in rows {
            distributions.insert(row.try_get("account")?, row.try_get("points")?);
        }

        Ok(distributions)
    }

    pub async fn get_points_leaderboard(
        &self,
        brand: String,
        page_index: usize,
        page_size: usize,
        account: Option<Address>,
    ) -> anyhow::Result<Leaderboard> {
        let from_rank = if page_index == 0 {
            0i32
        } else {
            ((page_index - 1) * page_size) as i32
        };
        let to_rank = from_rank + (page_size as i32);

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "WITH valid_distributions AS (
                        SELECT d.account, d.amount
                        FROM distributions d
                        JOIN campaigns c ON c.chain_type = d.chain_type
                            AND c.chain_id = d.chain_id
                            AND c.id = d.campaign_id
                        LEFT JOIN blacklists b ON c.chain_type = b.chain_type
                            AND c.chain_id = b.chain_id
                            AND c.id = b.campaign_id
                        WHERE c.brand = $1
                            AND (b.items IS NULL OR NOT (d.account = ANY(b.items)))
                    ),
                    total_points AS (SELECT SUM(amount) AS total_amount FROM valid_distributions),
                    aggregated_distributions AS (
                        SELECT account, SUM(amount) AS total_amount
                        FROM valid_distributions
                        GROUP BY account
                    ),
                    ranked_distributions AS (
                        SELECT
                            ad.account,
                            ad.total_amount AS amount,
                            (ad.total_amount / tp.total_amount) AS weight,
                            ROW_NUMBER() OVER (ORDER BY ad.total_amount DESC) AS rank
                        FROM aggregated_distributions ad, total_points tp
                    )
                    SELECT
                        (SELECT COUNT(*) FROM ranked_distributions) AS total_items,
                        account,
                        amount,
                        weight,
                        rank
                    FROM ranked_distributions rd
                    WHERE (rd.rank > $2 AND rd.rank <= $3)
                        OR (rd.account = $4 AND $4 IS NOT NULL)
                    ORDER BY rd.rank",
                &[
                    (&brand, Type::VARCHAR),
                    (&from_rank, Type::INT4),
                    (&to_rank, Type::INT4),
                    (&account, Type::BYTEA),
                ],
            )
            .await?;

        if rows.is_empty() {
            return Ok(Leaderboard {
                items: vec![],
                total_items: 0,
            });
        }

        let total_items: i64 = rows.first().unwrap().try_get("total_items")?;

        let mut items = vec![];
        for row in rows.into_iter() {
            items.push(LeaderboardItem {
                account: row.try_get("account")?,
                weight: row.try_get("weight")?,
                position: row.try_get("rank")?,
                distributed: row.try_get("amount")?,
            });
        }

        Ok(Leaderboard {
            total_items: total_items as usize,
            items,
        })
    }

    pub async fn get_distributions_in_range(
        &self,
        brand: String,
        from: NaiveDateTime,
        to: NaiveDateTime,
        chain_id: Option<i32>,
    ) -> anyhow::Result<HashMap<Address, f64>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    ds.account AS account,
                    SUM(ds.amount) AS points
                FROM distribution_snapshots ds
                    JOIN campaigns c
                    ON c.chain_type = ds.chain_type
                        AND c.chain_id = ds.chain_id
                        AND c.id = ds.campaign_id
                WHERE c.brand = $1
                    AND ds.timestamp >= to_timestamp($2)
                    AND ds.timestamp < to_timestamp($3)
                    AND ($4::INTEGER IS NULL OR c.chain_id = $4)
                GROUP BY ds.account",
                &[
                    (&brand, Type::VARCHAR),
                    (&from, Type::TIMESTAMP),
                    (&to, Type::TIMESTAMP),
                    (&chain_id, Type::INT4),
                ],
            )
            .await?;

        let mut items = HashMap::new();
        for row in rows.into_iter() {
            let account: Address = row.try_get("account")?;
            let points: f64 = row.try_get("points")?;
            items.insert(account, points);
        }

        Ok(items)
    }
}
