use std::collections::HashMap;

use alloy::primitives::{B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

pub struct ReceivedReward {
    pub address: Address,
    pub amount: U256,
    pub usd_price: Option<f64>,
}

pub struct TokensRank {
    pub account: Address,
    pub weight: f64,
    pub position: i64,
    pub distributed: Vec<ReceivedReward>,
}

pub struct PointsRank {
    pub account: Address,
    pub weight: f64,
    pub position: i64,
    pub distributed: U256,
}

pub enum LeaderboardRanks {
    Points { ranks: Vec<PointsRank> },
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
        campaign_id: String,
        account: Option<Address>,
    ) -> anyhow::Result<Leaderboard> {
        if let Ok(id) = campaign_id.parse::<B256>()
            && let Some(leaderboard) = self
                .get_metronome_leaderboard(chain_type, chain_id, id, account)
                .await
                .context("Could not fetch leaderboard from metronome")?
        {
            Ok(leaderboard)
        } else if let Ok(id) = campaign_id.parse::<i32>() {
            self.get_points_distributor_leaderboard(chain_type, chain_id, id, account)
                .await
                .context("Could not fetch leaderboard from points distributor")?
                .with_context(|| format!("No leaderboard for campaign with id {campaign_id} in chain with type {chain_type} and id {chain_id}"))
        } else {
            anyhow::bail!("Wrong format for passed id {campaign_id}");
        }
    }

    async fn get_metronome_leaderboard(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: B256,
        account: Option<Address>,
    ) -> anyhow::Result<Option<Leaderboard>> {
        let row = self
            .metronome
            .get()
            .await?
            .query_opt(
                "SELECT
                    c.updated_at,
                    c.snapshotted_at,
                    BOOL_OR(d.asset IS NULL) AS points
                FROM campaigns c
                    JOIN distributables d
                        ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.id = $3
                GROUP BY c.updated_at, c.snapshotted_at",
                &[&chain_type, &chain_id, &campaign_id],
            )
            .await?;

        if row.is_none() {
            return Ok(None);
        }

        let row = row.unwrap();

        let updated_at: Option<NaiveDateTime> = row.try_get("updated_at")?;
        let snapshotted_at: Option<NaiveDateTime> = row.try_get("snapshotted_at")?;

        if updated_at.is_none() && snapshotted_at.is_none() {
            // never snapshotted nor updated (for point campaigns) case, return an empty leaderboard
            return Ok(Some(Leaderboard {
                updated_at: None,
                ranks: LeaderboardRanks::Tokens { ranks: vec![] },
            }));
        }

        let points: bool = row.try_get("points")?;

        let leaderboard = if !points {
            // dealing with a tokens campaign

            let rows = self
                .metronome
                .get()
                .await?
                .query_typed(
                    "WITH total_rewards AS (
                        SELECT
                            chain_type,
                            chain_id,
                            campaign_id,
                            asset,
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
                            asset
                    ), ranked_claims AS (
                        SELECT
                            c.account,
                            c.asset,
                            d.id AS distributable_id,
                            c.amount,
                            ROUND((c.amount / tr.amount), 4)::DOUBLE PRECISION AS weight,
                            ROW_NUMBER() OVER (
                                PARTITION BY c.asset
                                ORDER BY c.amount DESC
                            ) AS rank
                        FROM claims c
                            LEFT JOIN LATERAL (
                                SELECT id
                                FROM distributables d
                                WHERE d.chain_type = c.chain_type
                                    AND d.chain_id = c.chain_id
                                    AND d.campaign_id = c.campaign_id
                                    AND d.asset = c.asset
                                ORDER BY d.inserted_at DESC
                                LIMIT 1
                            ) d ON TRUE
                            JOIN total_rewards tr
                                ON c.chain_type = tr.chain_type
                                AND c.chain_id = tr.chain_id
                                AND c.campaign_id = tr.campaign_id
                                AND c.asset = tr.asset
                        WHERE c.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                            AND c.account != '\\x0000000000000000000000000000000000000000000000000000000000000000'
                    )
                    SELECT
                        rc.account,
                        rc.asset,
                        rc.amount,
                        rc.weight,
                        rc.rank,
                        ldup.usd_price
                    FROM ranked_claims rc
                    LEFT JOIN LATERAL (
                        SELECT usd_price
                        FROM distributable_usd_prices dup
                        WHERE dup.distributable_id = rc.distributable_id
                        ORDER BY dup.inserted_at DESC
                        LIMIT 1
                    ) ldup ON TRUE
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
                let asset = row.try_get("asset")?;
                let amount: U256 = row.try_get("amount")?;
                let weight: f64 = row.try_get("weight")?;
                let position: i64 = row.try_get("rank")?;
                let usd_price: Option<f64> = row.try_get("usd_price")?;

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
                        address: asset,
                        amount,
                        usd_price,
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
                .metronome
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
                point_ranks.push(PointsRank {
                    account: row.try_get("account")?,
                    weight: row.try_get("weight")?,
                    position: row.try_get("rank")?,
                    distributed: row.try_get("amount")?,
                });
            }
            Leaderboard {
                updated_at,
                ranks: LeaderboardRanks::Points { ranks: point_ranks },
            }
        };

        Ok(Some(leaderboard))
    }

    async fn get_points_distributor_leaderboard(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        campaign_id: i32,
        account: Option<Address>,
    ) -> anyhow::Result<Option<Leaderboard>> {
        let row = self
            .points_distributor
            .get()
            .await?
            .query_opt(
                "SELECT updated_at
                FROM campaigns
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND id = $3",
                &[&chain_type, &chain_id, &campaign_id],
            )
            .await?;

        if row.is_none() {
            return Ok(None);
        }
        let row = row.unwrap();

        let updated_at: Option<NaiveDateTime> = row.try_get("updated_at")?;
        if updated_at.is_none() {
            return Ok(None);
        }

        let rows = self
            .points_distributor
            .get()
            .await?
            .query_typed(
                "WITH total_points AS (
                    SELECT SUM(amount) AS total_amount
                    FROM distributions
                    WHERE chain_type = $1
                        AND chain_id = $2
                        AND campaign_id = $3
                ),
                ranked_distributions AS (
                    SELECT
                        d.account,
                        d.amount,
                        ROUND((d.amount / tp.total_amount)::NUMERIC, 4)::DOUBLE PRECISION AS weight,
                        ROW_NUMBER() OVER (ORDER BY d.amount DESC) AS rank
                    FROM distributions d, total_points tp
                    WHERE d.chain_type = $1
                        AND d.chain_id = $2
                        AND d.campaign_id = $3
                        AND d.account != '\\x0000000000000000000000000000000000000000'::BYTEA
                        AND d.account != '\\x0000000000000000000000000000000000000000000000000000000000000000'::BYTEA
                )
                SELECT
                    account,
                    amount,
                    weight,
                    rank
                FROM ranked_distributions
                WHERE rank <= 5
                    OR (account = $4 AND $4 IS NOT NULL)",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&campaign_id, Type::INT4),
                    (&account, Type::BYTEA),
                ],
            )
            .await?;

        // dealing with a points campaign
        let mut point_ranks = vec![];
        for row in rows.into_iter() {
            let distributed: f64 = row.try_get("amount")?;
            let distributed = U256::from((distributed * 1.0e18).trunc());

            point_ranks.push(PointsRank {
                account: row.try_get("account")?,
                weight: row.try_get("weight")?,
                position: row.try_get("rank")?,
                distributed,
            });
        }

        Ok(Some(Leaderboard {
            updated_at,
            ranks: LeaderboardRanks::Points { ranks: point_ranks },
        }))
    }
}
