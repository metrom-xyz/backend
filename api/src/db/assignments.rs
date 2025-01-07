use std::collections::HashMap;

use alloy::primitives::{Address, B256, U256};
use chrono::NaiveDateTime;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError};

pub struct RewardsRank {
    pub account: Address,
    pub weight: f64,
    pub position: i64,
    pub distributed: HashMap<Address, U256>,
}

pub struct PointsRank {
    pub account: Address,
    pub weight: f64,
    pub position: i64,
    pub distributed: U256,
}

pub enum LeaderboardRanks {
    Points(Vec<PointsRank>),
    Rewards(Vec<RewardsRank>),
}

impl LeaderboardRanks {
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Points(ranks) => ranks.is_empty(),
            Self::Rewards(ranks) => ranks.is_empty(),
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
        chain_id: i32,
        campaign_id: B256,
        account: Option<Address>,
    ) -> Result<Leaderboard, ReadDbError> {
        let row = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_one(
                "SELECT
                    c.updated_at,
                    c.snapshotted_at,
                    p.amount AS points
                FROM campaigns c
                    LEFT JOIN points p
                        ON c.chain_id = p.chain_id
                        AND c.id = p.campaign_id
                WHERE c.chain_id = $1 AND c.id = $2",
                &[&chain_id, &campaign_id],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let updated_at: Option<NaiveDateTime> = row
            .try_get("updated_at")
            .map_err(ReadDbError::Deserialize)?;
        let snapshotted_at: Option<NaiveDateTime> = row
            .try_get("snapshotted_at")
            .map_err(ReadDbError::Deserialize)?;

        if updated_at.is_none() && snapshotted_at.is_none() {
            return Ok(Leaderboard {
                updated_at: None,
                ranks: LeaderboardRanks::Points(vec![]),
            });
        }

        let points: Option<U256> = row.try_get("points").map_err(ReadDbError::Deserialize)?;

        let leaderboard = if points.is_none() {
            // dealing with a rewards campaign

            let rows = self
                .0
                .get()
                .await
                .map_err(ReadDbError::Connect)?
                .query_typed(
                    "WITH total_rewards AS (
                        SELECT
                            chain_id,
                            campaign_id,
                            token_address,
                            SUM(amount) AS amount
                        FROM claims
                        WHERE chain_id = $1
                            AND campaign_id = $2
                            AND account != '\\x0000000000000000000000000000000000000000'::BYTEA
                        GROUP BY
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
                                ON c.chain_id = tr.chain_id
                                AND c.campaign_id = tr.campaign_id
                                AND c.token_address = tr.token_address
                        WHERE c.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                    )
                    SELECT
                        account,
                        token_address,
                        amount,
                        weight,
                        rank
                    FROM ranked_claims
                    WHERE rank <= 5
                        OR (account = $3 AND $3 IS NOT NULL)",
                    &[
                        (&chain_id, Type::INT4),
                        (&campaign_id, Type::BYTEA),
                        (&account.map(|account| account.0), Type::BYTEA),
                    ],
                )
                .await
                .map_err(ReadDbError::Fetch)?;

            let mut reward_ranks: HashMap<Address, RewardsRank> = HashMap::new();
            for row in rows.into_iter() {
                let account = Address(row.try_get("account").map_err(ReadDbError::Deserialize)?);
                let token_address = Address(
                    row.try_get("token_address")
                        .map_err(ReadDbError::Deserialize)?,
                );
                let amount: U256 = row.try_get("amount").map_err(ReadDbError::Deserialize)?;
                let weight: f64 = row.try_get("weight").map_err(ReadDbError::Deserialize)?;
                let position: i64 = row.try_get("rank").map_err(ReadDbError::Deserialize)?;

                *reward_ranks
                    .entry(account)
                    .or_insert_with(|| RewardsRank {
                        account,
                        weight,
                        position,
                        distributed: HashMap::new(),
                    })
                    .distributed
                    .entry(token_address)
                    .or_default() += amount;
            }

            Leaderboard {
                updated_at: snapshotted_at,
                ranks: LeaderboardRanks::Rewards(reward_ranks.into_values().collect()),
            }
        } else {
            // dealing with a points campaign

            let rows = self
                .0
                .get()
                .await
                .map_err(ReadDbError::Connect)?
                .query_typed(
                    "WITH total_points AS (
                        SELECT SUM(amount) AS total_amount
                        FROM point_assignments
                        WHERE chain_id = $1 
                            AND campaign_id = $2
                            AND account != '\\x0000000000000000000000000000000000000000'::BYTEA
                    ),
                    ranked_point_assignments AS (
                        SELECT
                            pa.account,
                            pa.amount,
                            ROUND((pa.amount / dp.total_amount), 4)::DOUBLE PRECISION AS weight,
                            ROW_NUMBER() OVER (ORDER BY pa.amount DESC) AS rank
                        FROM point_assignments pa, total_points dp
                        WHERE pa.chain_id = $1
                            AND pa.campaign_id = $2
                            AND pa.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                    )
                    SELECT
                        account,
                        amount,
                        weight,
                        rank
                    FROM ranked_point_assignments
                    WHERE rank <= 5
                        OR (account = $3 AND $3 IS NOT NULL)",
                    &[
                        (&chain_id, Type::INT4),
                        (&campaign_id, Type::BYTEA),
                        (&account.map(|account| account.0), Type::BYTEA),
                    ],
                )
                .await
                .map_err(ReadDbError::Fetch)?;

            // dealing with a points campaign
            let mut point_ranks = vec![];
            for row in rows.into_iter() {
                point_ranks.push(PointsRank {
                    account: Address(row.try_get("account").map_err(ReadDbError::Deserialize)?),
                    weight: row.try_get("weight").map_err(ReadDbError::Deserialize)?,
                    position: row.try_get("rank").map_err(ReadDbError::Deserialize)?,
                    distributed: row.try_get("amount").map_err(ReadDbError::Deserialize)?,
                });
            }
            Leaderboard {
                updated_at,
                ranks: LeaderboardRanks::Points(point_ranks),
            }
        };

        Ok(leaderboard)
    }
}
