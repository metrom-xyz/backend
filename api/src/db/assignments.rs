use std::collections::HashMap;

use alloy::primitives::{B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, chain_type::ChainType, serde::SerdeU256};
use serde::Serialize;
use tokio_postgres::types::Type;
use utoipa::ToSchema;

use super::Db;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ReceivedReward {
    /// The received reward address.
    pub address: Address,
    #[schema(value_type = String, example = "10000000")]
    /// The received reward amount.
    pub amount: SerdeU256,
}

#[derive(Serialize, ToSchema)]
pub struct TokensRank {
    /// The account.
    pub account: Address,
    /// Its weight.
    pub weight: f64,
    /// Its position in the total leaderboard.
    pub position: i64,
    #[schema(value_type = String, example = "10000000")]
    /// The received points amount.
    pub distributed: Vec<ReceivedReward>,
}

#[derive(Serialize, ToSchema)]
pub struct PointsRank {
    /// The account.
    pub account: Address,
    /// Its weight.
    pub weight: f64,
    /// Its position in the total leaderboard.
    pub position: i64,
    #[schema(value_type = String, example = "10000000")]
    /// The received points amount.
    pub distributed: SerdeU256,
}

#[derive(Serialize, ToSchema)]
#[serde(tag = "type")]
#[serde(rename_all = "kebab-case")]
pub enum LeaderboardRanks {
    #[serde(rename_all = "camelCase")]
    Points { ranks: Vec<PointsRank> },
    #[serde(rename_all = "camelCase")]
    Tokens { ranks: Vec<TokensRank> },
}

impl LeaderboardRanks {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Points { ranks } => ranks.is_empty(),
            Self::Tokens { ranks } => ranks.is_empty(),
        }
    }
}

pub struct Leaderboard {
    pub updated_at: Option<NaiveDateTime>,
    pub ranks: LeaderboardRanks,
}

impl Db {
    pub async fn get_leaderboard(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
        account: Option<Address>,
    ) -> anyhow::Result<Leaderboard> {
        let row = self
            .0
            .get()
            .await?
            .query_one(
                "SELECT
                    c.updated_at,
                    c.snapshotted_at,
                    bool_or(d.asset IS NULL) AS points
                FROM campaigns c
                    JOIN distributables d
                        ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.id = $3
                GROUP BY c.updated_at, c.snapshotted_at;",
                &[&chain_type, &chain_id, &campaign_id],
            )
            .await?;

        let updated_at: Option<NaiveDateTime> = row.try_get("updated_at")?;
        let snapshotted_at: Option<NaiveDateTime> = row.try_get("snapshotted_at")?;

        if updated_at.is_none() && snapshotted_at.is_none() {
            return Ok(Leaderboard {
                updated_at: None,
                ranks: LeaderboardRanks::Points { ranks: vec![] },
            });
        }

        let points: bool = row.try_get("points")?;

        let leaderboard = if !points {
            // dealing with a tokens campaign

            let rows = self
                .0
                .get()
                .await?
                .query_typed(
                    "WITH total_rewards AS (
                        SELECT
                            chain_type,
                            chain_id,
                            campaign_id,
                            token_address,
                            SUM(amount) AS amount
                        FROM claims
                        WHERE chain_type = $1
                            AND chain_id = $2
                            AND campaign_id = $3
                            AND account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND account != '\\x0000000000000000000000000000000000000000000000000000000000000000'::BYTEA
                        GROUP BY
                            chain_type,
                            chain_id,
                            campaign_id,
                            token_address
                    ), ranked_claims AS (
                        SELECT
                            c.account,
                            c.token_address,
                            c.amount,
                            ROUND((c.amount / tr.amount), 4)::DOUBLE PRECISION AS weight,
                            ROW_NUMBER() OVER (
                                PARTITION BY c.token_address
                                ORDER BY c.amount DESC
                            ) AS rank
                        FROM claims c
                            JOIN total_rewards tr
                                ON c.chain_type = tr.chain_type
                                AND c.chain_id = tr.chain_id
                                AND c.campaign_id = tr.campaign_id
                                AND c.token_address = tr.token_address
                        WHERE c.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND c.account != '\\x0000000000000000000000000000000000000000000000000000000000000000'
                    )
                    SELECT
                        account,
                        token_address,
                        amount,
                        weight,
                        rank
                    FROM ranked_claims
                    WHERE rank <= 5
                        OR (account = $4 AND $4 IS NOT NULL)",
                    &[
                        (&chain_type, Type::VARCHAR),
                        (&chain_id, Type::INT4),
                        (&campaign_id, Type::BYTEA),
                        (&account, Type::BYTEA),
                    ],
                )
                .await?;

            let mut token_ranks: HashMap<Address, TokensRank> = HashMap::new();
            for row in rows.into_iter() {
                let account = row.try_get("account")?;
                let token_address = row.try_get("token_address")?;
                let amount: U256 = row.try_get("amount")?;
                let weight: f64 = row.try_get("weight")?;
                let position: i64 = row.try_get("rank")?;

                token_ranks
                    .entry(account)
                    .or_insert_with(|| TokensRank {
                        account,
                        weight,
                        position,
                        distributed: vec![],
                    })
                    .distributed
                    .push(ReceivedReward {
                        address: token_address,
                        amount: amount.into(),
                    });
            }

            Leaderboard {
                updated_at: snapshotted_at,
                ranks: LeaderboardRanks::Tokens {
                    ranks: token_ranks.into_values().collect(),
                },
            }
        } else {
            // dealing with a points campaign

            let rows = self
                .0
                .get()
                .await?
                .query_typed(
                    "WITH total_points AS (
                        SELECT SUM(amount) AS total_amount
                        FROM assignments
                        WHERE chain_type = $1
                            AND chain_id = $2
                            AND campaign_id = $3
                            AND asset IS NULL
                            AND account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND account != '\\x0000000000000000000000000000000000000000000000000000000000000000'::BYTEA
                    ),
                    ranked_point_assignments AS (
                        SELECT
                            a.account,
                            a.amount,
                            ROUND((a.amount / dp.total_amount), 4)::DOUBLE PRECISION AS weight,
                            ROW_NUMBER() OVER (ORDER BY a.amount DESC) AS rank
                        FROM assignments a, total_points dp
                        WHERE a.chain_type = $1
                            AND a.chain_id = $2
                            AND a.campaign_id = $3
                            AND a.asset IS NULL
                            AND a.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND a.account != '\\x0000000000000000000000000000000000000000000000000000000000000000'::BYTEA
                    )
                    SELECT
                        account,
                        amount,
                        weight,
                        rank
                    FROM ranked_point_assignments
                    WHERE rank <= 5
                        OR (account = $4 AND $4 IS NOT NULL)",
                    &[
                        (&chain_type, Type::VARCHAR),
                        (&chain_id, Type::INT4),
                        (&campaign_id, Type::BYTEA),
                        (&account, Type::BYTEA),
                    ],
                )
                .await?;

            // dealing with a points campaign
            let mut point_ranks = vec![];
            for row in rows.into_iter() {
                let distributed: U256 = row.try_get("amount")?;

                point_ranks.push(PointsRank {
                    account: row.try_get("account")?,
                    weight: row.try_get("weight")?,
                    position: row.try_get("rank")?,
                    distributed: distributed.into(),
                });
            }
            Leaderboard {
                updated_at,
                ranks: LeaderboardRanks::Points { ranks: point_ranks },
            }
        };

        Ok(leaderboard)
    }
}
