use std::collections::HashMap;

use alloy::primitives::{Address, B256, U256};
use chrono::NaiveDateTime;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError};

pub struct RewardsReceiver {
    pub address: Address,
    pub received: Vec<(Address, U256)>,
}

pub struct PointsReceiver {
    pub address: Address,
    pub received: U256,
}

pub enum LeaderboardItems {
    Points(Vec<PointsReceiver>),
    Rewards(Vec<RewardsReceiver>),
}

pub struct Leaderboard {
    pub updated_at: NaiveDateTime,
    pub items: LeaderboardItems,
}

impl Db {
    pub async fn get_leaderboard(
        &self,
        chain_id: i32,
        campaign_id: B256,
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

        let updated_at: NaiveDateTime = row
            .try_get("updated_at")
            .map_err(ReadDbError::Deserialize)?;
        let snapshotted_at: NaiveDateTime = row
            .try_get("snapshotted_at")
            .map_err(ReadDbError::Deserialize)?;
        let points: Option<U256> = row.try_get("points").map_err(ReadDbError::Deserialize)?;

        let leaderboard = if points.is_none() {
            // dealing with a rewards campaign

            let rows = self
                .0
                .get()
                .await
                .map_err(ReadDbError::Connect)?
                .query_typed(
                    "WITH top_claims AS (
                        SELECT
                            account,
                            token_address,
                            amount,
                            ROW_NUMBER() OVER (
                                PARTITION BY token_address
                                ORDER BY amount DESC
                            ) AS rank
                        FROM claims
                        WHERE chain_id = $1 
                            AND campaign_id = $2
                            AND account != '\\x0000000000000000000000000000000000000000'
                    )
                    SELECT
                        account,
                        token_address,
                        amount
                    FROM top_claims
                    WHERE rank <= 5",
                    &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
                )
                .await
                .map_err(ReadDbError::Fetch)?;

            let mut reward_receivers: HashMap<Address, HashMap<Address, U256>> = HashMap::new();
            for row in rows.into_iter() {
                let account = Address(row.try_get("account").map_err(ReadDbError::Deserialize)?);
                let token_address = Address(
                    row.try_get("token_address")
                        .map_err(ReadDbError::Deserialize)?,
                );
                let amount: U256 = row.try_get("amount").map_err(ReadDbError::Deserialize)?;

                *reward_receivers
                    .entry(account)
                    .or_default()
                    .entry(token_address)
                    .or_default() = amount;
            }

            Leaderboard {
                updated_at: snapshotted_at,
                items: LeaderboardItems::Rewards(
                    reward_receivers
                        .into_iter()
                        .map(|(account, token_amounts)| RewardsReceiver {
                            address: account,
                            received: token_amounts.into_iter().collect(),
                        })
                        .collect(),
                ),
            }
        } else {
            // dealing with a points campaign

            let rows = self
                .0
                .get()
                .await
                .map_err(ReadDbError::Connect)?
                .query_typed(
                    "SELECT account, amount
                    FROM point_assignments
                    WHERE chain_id = $1
                        AND campaign_id = $2
                        AND account != '\\x0000000000000000000000000000000000000000'",
                    &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
                )
                .await
                .map_err(ReadDbError::Fetch)?;

            // dealing with a points campaign
            let mut point_receivers = vec![];
            for row in rows.into_iter() {
                point_receivers.push(PointsReceiver {
                    address: Address(row.try_get("account").map_err(ReadDbError::Deserialize)?),
                    received: row.try_get("amount").map_err(ReadDbError::Deserialize)?,
                });
            }
            Leaderboard {
                updated_at,
                items: LeaderboardItems::Points(point_receivers),
            }
        };

        Ok(leaderboard)
    }
}
