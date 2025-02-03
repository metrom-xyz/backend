use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, FixedBytes, B256, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{campaign_kind::CampaignKind, liquity_v2::LiquityV2Target};
use thiserror::Error;
use tokio_postgres::{types::Type, Row};

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    db::Db,
    types::{
        campaigns::{
            Distributions, KpiMeasurement, ProcessableAmmPool, ProcessableCampaign,
            ProcessableDistributables, ProcessableTarget, Reward,
        },
        positions::UpdatedPositions,
    },
};

struct UpdateRewardAssignmentsParams {
    pub token_addresses: Vec<FixedBytes<20>>,
    pub accounts: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

struct UpdateAmmPoolLiquidityPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub liquidities: Vec<U256>,
    pub directs: Vec<Option<bool>>,
    pub lower_ticks: Vec<Option<I256>>,
    pub upper_ticks: Vec<Option<I256>>,
}

struct UpdateLiquityV2DebtPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub debts: Vec<U256>,
}

struct UpdateLiquityV2CollateralPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub token_addresses: Vec<FixedBytes<20>>,
    pub depositeds: Vec<U256>,
}

#[derive(Error, Debug)]
pub enum GetProcessableCampaignsError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not fetch data from the database")]
    Fetch(#[source] tokio_postgres::Error),
    #[error("Could not extract data from the query result")]
    Extract(#[source] tokio_postgres::Error),
    #[error("No points nor rewards are attached to the campaign with id {0}")]
    NoDistributables(B256),
    #[error("No goal is attached to the campaign with id {0}")]
    NoGoal(B256),
    #[error("Row with no reward returned for rewards campaign with id {0}")]
    NoReward(B256),
}

#[derive(Error, Debug)]
pub enum SaveProcessedCampaignsError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not initiate database transaction")]
    Transaction(#[source] tokio_postgres::Error),
    #[error("Could not update reward assignments into the database")]
    UpdateRewardAssignments(#[source] tokio_postgres::Error),
    #[error("Could not update point assignments into the database")]
    UpdatePointAssignments(#[source] tokio_postgres::Error),
    #[error("Could not update AMM pool liquidity positions into the database")]
    UpdateAmmPoolLiquidityPositions(#[source] tokio_postgres::Error),
    #[error("Could not update Liquity v2 debt positions into the database")]
    UpdateLiquityV2DebtPositions(#[source] tokio_postgres::Error),
    #[error("Could not update Liquity v2 collateral positions into the database")]
    UpdateLiquityV2CollateralPositions(#[source] tokio_postgres::Error),
    #[error("Could not update the campaign into the database")]
    UpdateCampaign(#[source] tokio_postgres::Error),
    #[error("Could not insert KPI measurement into the database")]
    InsertKpiMeasurement(#[source] tokio_postgres::Error),
    #[error("Could not commit the update transaction to the database")]
    Commit(#[source] tokio_postgres::Error),
}

impl Db {
    pub async fn get_processable_campaigns(
        &self,
        chain_id: i32,
        update_time: &NaiveDateTime,
    ) -> Result<Vec<ProcessableCampaign>, GetProcessableCampaignsError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(GetProcessableCampaignsError::Connect)?
            .query_typed(
                "SELECT 
                    c.id,
                    c.from,
                    c.to,
                    c.updated_at,
                    c.kind,
                    p.amm,
                    p.dex,
                    p.address AS pool_address,
                    p.tick,
                    l.brand AS liquity_v2_targeted_brand,
                    l.collaterals AS liquity_v2_targeted_collaterals,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount,
                    po.amount AS points_amount,
                    s.body AS specification
                FROM campaigns c
                    LEFT JOIN amm_pools p ON c.chain_id = p.chain_id
                        AND c.id = p.campaign_id
                    LEFT JOIN liquity_v2_targets l ON c.chain_id = l.chain_id
                        AND c.id = l.campaign_id
                    LEFT JOIN rewards r ON c.chain_id = r.chain_id
                        AND c.id = r.campaign_id
                    LEFT JOIN points po ON c.chain_id = po.chain_id
                        AND c.id = po.campaign_id
                    LEFT JOIN specifications s ON c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.chain_id = $1
                    AND c.valid = TRUE
                    AND c.from <= $2
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[(&chain_id, Type::INT4), (&update_time, Type::TIMESTAMP)],
            )
            .await
            .map_err(GetProcessableCampaignsError::Fetch)?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row
                .try_get("id")
                .map_err(GetProcessableCampaignsError::Extract)?;

            let points: Option<U256> = row
                .try_get("points_amount")
                .map_err(GetProcessableCampaignsError::Extract)?;

            let reward = if let Some(address) = row
                .try_get::<_, Option<FixedBytes<20>>>("reward_address")
                .map_err(GetProcessableCampaignsError::Extract)?
            {
                Some(Reward {
                    token_address: Address(address),
                    amount: row
                        .try_get("reward_amount")
                        .map_err(GetProcessableCampaignsError::Extract)?,
                })
            } else {
                None
            };

            let entry = campaigns.entry(id);
            match entry {
                Entry::Vacant(entry) => {
                    let target = match row
                        .try_get("kind")
                        .map_err(GetProcessableCampaignsError::Extract)?
                    {
                        CampaignKind::AmmPoolLiquidity => {
                            ProcessableTarget::AmmPoolLiquidity(ProcessableAmmPool {
                                address: Address(
                                    row.try_get("pool_address")
                                        .map_err(GetProcessableCampaignsError::Extract)?,
                                ),
                                amm: row
                                    .try_get("amm")
                                    .map_err(GetProcessableCampaignsError::Extract)?,
                                dex: row
                                    .try_get("dex")
                                    .map_err(GetProcessableCampaignsError::Extract)?,
                                tick: row
                                    .try_get("tick")
                                    .map_err(GetProcessableCampaignsError::Extract)?,
                            })
                        }
                        CampaignKind::LiquityV2Debt => ProcessableTarget::LiquityV2Debt(
                            decode_liquity_v2_target(&row)
                                .map_err(GetProcessableCampaignsError::Extract)?,
                        ),
                        CampaignKind::LiquityV2Collateral => {
                            ProcessableTarget::LiquityV2Collateral(
                                decode_liquity_v2_target(&row)
                                    .map_err(GetProcessableCampaignsError::Extract)?,
                            )
                        }
                        CampaignKind::LiquityV2StabilityPool => {
                            ProcessableTarget::LiquityV2StabilityPool(
                                decode_liquity_v2_target(&row)
                                    .map_err(GetProcessableCampaignsError::Extract)?,
                            )
                        }
                    };

                    let specification: Option<metrom_commons::types::specification::Specification> =
                        row.try_get("specification")
                            .map_err(GetProcessableCampaignsError::Extract)?;

                    let distributables = if let Some(points) = points {
                        ProcessableDistributables::Points(points)
                    } else if let Some(reward) = reward {
                        ProcessableDistributables::Rewards(vec![reward])
                    } else {
                        return Err(GetProcessableCampaignsError::NoDistributables(id));
                    };

                    entry.insert(ProcessableCampaign {
                        id,
                        from: row
                            .try_get("from")
                            .map_err(GetProcessableCampaignsError::Extract)?,
                        to: row
                            .try_get("to")
                            .map_err(GetProcessableCampaignsError::Extract)?,
                        target,
                        specification,
                        updated_at: row
                            .try_get("updated_at")
                            .map_err(GetProcessableCampaignsError::Extract)?,
                        distributables,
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
                    let reward = reward.ok_or(GetProcessableCampaignsError::NoReward(id))?;
                    match entry.into_mut().distributables {
                        ProcessableDistributables::Rewards(ref mut rewards) => rewards.push(reward),
                        ProcessableDistributables::Points(_) => {
                            return Err(GetProcessableCampaignsError::NoReward(id))
                        }
                    };
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn save_processed_campaign(
        &self,
        chain_id: i32,
        updated_campaign: ProcessableCampaign,
        updated_distributions: Distributions,
        updated_positions: UpdatedPositions,
        kpi_reward_distribution: Option<KpiMeasurement>,
    ) -> Result<(), SaveProcessedCampaignsError> {
        let mut client = self
            .0
            .get()
            .await
            .map_err(SaveProcessedCampaignsError::Connect)?;
        let transaction = client
            .transaction()
            .await
            .map_err(SaveProcessedCampaignsError::Transaction)?;

        match updated_distributions {
            Distributions::Rewards(assignments) => {
                for updates in assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
                    let params = updates.iter().fold(
                        UpdateRewardAssignmentsParams {
                            token_addresses: vec![],
                            accounts: vec![],
                            amounts: vec![],
                        },
                        |mut acc, update| {
                            acc.token_addresses.push(update.token_address.0);
                            acc.accounts.push(update.account.0);
                            acc.amounts.push(update.amount);

                            acc
                        },
                    );

                    transaction
                        .execute(
                            "INSERT INTO reward_assignments(chain_id, campaign_id, token_address, account, amount)
                            SELECT $1, $2, token_address, account, amount
                            FROM UNNEST($3::BYTEA[], $4::BYTEA[], $5::NUMERIC[])
                            AS t(token_address, account, amount)
                            ON CONFLICT (chain_id, campaign_id, account, token_address)
                            DO UPDATE
                            SET amount = reward_assignments.amount + EXCLUDED.amount",
                            &[
                                &chain_id,
                                &updated_campaign.id,
                                &params.token_addresses,
                                &params.accounts,
                                &params.amounts,
                            ],
                        )
                        .await
                        .map_err(SaveProcessedCampaignsError::UpdateRewardAssignments)?;
                }
            }
            Distributions::Points(assignments) => {
                for updates in assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
                    let params = updates.iter().fold((vec![], vec![]), |mut acc, update| {
                        acc.0.push(update.account.0);
                        acc.1.push(update.amount);
                        acc
                    });

                    transaction
                        .execute(
                            "INSERT INTO point_assignments(chain_id, campaign_id, account, amount)
                            SELECT $1, $2, account, amount
                            FROM UNNEST($3::BYTEA[], $4::NUMERIC[])
                            AS t(account, amount)
                            ON CONFLICT (chain_id, campaign_id, account)
                            DO UPDATE
                            SET amount = point_assignments.amount + EXCLUDED.amount",
                            &[&chain_id, &updated_campaign.id, &params.0, &params.1],
                        )
                        .await
                        .map_err(SaveProcessedCampaignsError::UpdatePointAssignments)?;
                }
            }
        }

        // TODO: split this into separate functions to tidy up
        match updated_positions {
            UpdatedPositions::AmmPoolLiquidity(updated_positions) => {
                for updates in updated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
                    let params = updates.iter().fold(
                        UpdateAmmPoolLiquidityPositionsParams {
                            ids: vec![],
                            owners: vec![],
                            directs: vec![],
                            lower_ticks: vec![],
                            upper_ticks: vec![],
                            liquidities: vec![],
                        },
                        |mut acc, update| {
                            acc.ids.push(&update.id);
                            acc.owners.push(update.owner.0);
                            acc.directs.push(update.direct);
                            acc.lower_ticks.push(update.lower_tick);
                            acc.upper_ticks.push(update.upper_tick);
                            acc.liquidities.push(update.liquidity);

                            acc
                        },
                    );

                    transaction
                        .execute(
                            "INSERT INTO amm_pool_liquidity_positions(
                                chain_id,
                                campaign_id,
                                id,
                                owner,
                                direct,
                                lower_tick,
                                upper_tick,
                                liquidity
                            )
                            SELECT 
                                $1,
                                $2,
                                id,
                                owner,
                                direct,
                                lower_tick,
                                upper_tick,
                                liquidity
                            FROM UNNEST (
                                $3::BYTEA[],
                                $4::BYTEA[],
                                $5::BOOLEAN[],
                                $6::NUMERIC[],
                                $7::NUMERIC[],
                                $8::NUMERIC[]
                            ) AS t(
                                id,
                                owner,
                                direct,
                                lower_tick,
                                upper_tick,
                                liquidity
                            )
                            ON CONFLICT (
                                chain_id,
                                campaign_id,
                                id
                            )
                            DO UPDATE
                            SET
                                liquidity = EXCLUDED.liquidity,
                                owner = EXCLUDED.owner
                            ",
                            &[
                                &chain_id,
                                &updated_campaign.id,
                                &params.ids,
                                &params.owners,
                                &params.directs,
                                &params.lower_ticks,
                                &params.upper_ticks,
                                &params.liquidities,
                            ],
                        )
                        .await
                        .map_err(SaveProcessedCampaignsError::UpdateAmmPoolLiquidityPositions)?;
                }
            }
            UpdatedPositions::LiquityV2Debt(updated_positions)
            | UpdatedPositions::LiquityV2StabilityPool(updated_positions) => {
                for updates in updated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
                    let params = updates.iter().fold(
                        UpdateLiquityV2DebtPositionsParams {
                            ids: vec![],
                            owners: vec![],
                            debts: vec![],
                        },
                        |mut acc, update| {
                            acc.ids.push(&update.id);
                            acc.owners.push(update.owner.0);
                            acc.debts.push(update.debt);

                            acc
                        },
                    );

                    transaction
                        .execute(
                            "INSERT INTO liquity_v2_debt_positions(
                                chain_id,
                                campaign_id,
                                id,
                                owner,
                                debt
                            )
                            SELECT 
                                $1,
                                $2,
                                id,
                                owner,
                                debt
                            FROM UNNEST (
                                $3::BYTEA[],
                                $4::BYTEA[],
                                $5::NUMERIC[]
                            ) AS t(
                                id,
                                owner,
                                debt
                            )
                            ON CONFLICT (
                                chain_id,
                                campaign_id,
                                id
                            )
                            DO UPDATE
                            SET
                                owner = EXCLUDED.owner,
                                debt = EXCLUDED.debt
                            ",
                            &[
                                &chain_id,
                                &updated_campaign.id,
                                &params.ids,
                                &params.owners,
                                &params.debts,
                            ],
                        )
                        .await
                        .map_err(SaveProcessedCampaignsError::UpdateLiquityV2DebtPositions)?;
                }
            }
            UpdatedPositions::LiquityV2Collateral(updated_positions) => {
                for updates in updated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
                    let params = updates.iter().fold(
                        UpdateLiquityV2CollateralPositionsParams {
                            ids: vec![],
                            owners: vec![],
                            token_addresses: vec![],
                            depositeds: vec![],
                        },
                        |mut acc, update| {
                            acc.ids.push(&update.id);
                            acc.owners.push(update.owner.0);
                            acc.token_addresses.push(update.token_address.0);
                            acc.depositeds.push(update.deposited);

                            acc
                        },
                    );

                    transaction
                        .execute(
                            "INSERT INTO liquity_v2_collateral_positions(
                                chain_id,
                                campaign_id,
                                id,
                                owner,
                                token_address,
                                deposited
                            )
                            SELECT 
                                $1,
                                $2,
                                id,
                                owner,
                                token_address,
                                deposited
                            FROM UNNEST (
                                $3::BYTEA[],
                                $4::BYTEA[],
                                $5::BYTEA[],
                                $6::NUMERIC[]
                            ) AS t(
                                id,
                                owner,
                                token_address,
                                deposited
                            )
                            ON CONFLICT (
                                chain_id,
                                campaign_id,
                                id,
                                token_address
                            )
                            DO UPDATE
                            SET
                                owner = EXCLUDED.owner,
                                deposited = EXCLUDED.deposited",
                            &[
                                &chain_id,
                                &updated_campaign.id,
                                &params.ids,
                                &params.owners,
                                &params.token_addresses,
                                &params.depositeds,
                            ],
                        )
                        .await
                        .map_err(SaveProcessedCampaignsError::UpdateLiquityV2CollateralPositions)?;
                }
            }
        }

        let updated_at = updated_campaign.updated_at;

        match updated_campaign.target {
            ProcessableTarget::AmmPoolLiquidity(amm_pool) => {
                transaction
                    .execute(
                        "UPDATE amm_pools SET tick = $1 WHERE chain_id = $2 AND campaign_id = $3",
                        &[&amm_pool.tick, &chain_id, &updated_campaign.id],
                    )
                    .await
                    .map_err(SaveProcessedCampaignsError::UpdateCampaign)?;
            }
            ProcessableTarget::LiquityV2Debt(_)
            | ProcessableTarget::LiquityV2Collateral(_)
            | ProcessableTarget::LiquityV2StabilityPool(_) => {}
        }

        transaction
            .execute(
                "UPDATE campaigns SET updated_at = $1 WHERE chain_id = $2 AND id = $3",
                &[&updated_at, &chain_id, &updated_campaign.id],
            )
            .await
            .map_err(SaveProcessedCampaignsError::UpdateCampaign)?;

        if let Some(kpi_reward_distribution) = kpi_reward_distribution {
            transaction.execute(
                "INSERT INTO kpi_measurements(chain_id, campaign_id, \"from\", \"to\", \"percentage\") VALUES ($1, $2, $3, $4, $5)",
                &[&chain_id, &updated_campaign.id, &kpi_reward_distribution.from, &kpi_reward_distribution.to, &kpi_reward_distribution.percentage],
            )
            .await
            .map_err(SaveProcessedCampaignsError::InsertKpiMeasurement)?;
        }

        transaction
            .commit()
            .await
            .map_err(SaveProcessedCampaignsError::Commit)?;

        Ok(())
    }
}

fn decode_liquity_v2_target(row: &Row) -> Result<LiquityV2Target, tokio_postgres::error::Error> {
    let collaterals: Vec<FixedBytes<20>> = row.try_get("liquity_v2_targeted_collaterals")?;

    Ok(LiquityV2Target {
        brand: row.try_get("liquity_v2_targeted_brand")?,
        collaterals: collaterals.into_iter().map(Address).collect(),
    })
}
