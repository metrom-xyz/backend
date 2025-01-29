use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, Bytes, FixedBytes, B256, I256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    amm::Amm,
    merkle_tree::{MerkleTree, RewardAssignment},
    specification::{KpiSpecification, Specification},
};
use thiserror::Error;
use tokio_postgres::types::Type;

use super::{Db, ReadDbError, RECORDS_CHUNK_SIZE};

#[derive(Clone, Debug)]
pub enum MeasurableCampaignTarget {
    AmmPoolTvl(Address),
}

#[derive(Clone, Debug)]
pub struct MeasurableCampaign {
    pub target: MeasurableCampaignTarget,
    pub kpi_specification: KpiSpecification,
}

#[derive(Clone, Debug)]
pub struct AmmPool {
    pub address: Address,
    pub amm: Amm,
    pub dex: String,
    pub tick: Option<I256>,
}

#[derive(Clone, Debug)]
pub struct LiquityV2Target {
    pub brand: String,
    pub collaterals: Vec<Address>,
}

#[derive(Debug)]
pub struct Reward {
    pub token_address: Address,
    pub amount: U256,
}

#[derive(Debug)]
pub enum ProcessableCampaignDistributables {
    Rewards(Vec<Reward>),
    Points(U256),
}

#[derive(Debug)]
pub enum ProcessableCampaignTarget {
    AmmPoolLiquidity(AmmPool),
    LiquityV2Debt(LiquityV2Target),
    LiquityV2Collateral(LiquityV2Target),
    // LiquityV2StabilityPoolDeposit(Address),
}

#[derive(Debug)]
pub struct ProcessableCampaign {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub target: ProcessableCampaignTarget,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: ProcessableCampaignDistributables,
}

#[derive(Debug)]
pub struct TargetedProcessableCampaign<T> {
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub target: T,
    pub specification: Option<Specification>,
    pub updated_at: Option<NaiveDateTime>,
    pub distributables: ProcessableCampaignDistributables,
}

#[derive(Debug)]
pub struct SnapshottableCampaign {
    pub id: B256,
    pub valid: bool,
    pub to: NaiveDateTime,
    pub created_at: NaiveDateTime,
    pub updated_at: Option<NaiveDateTime>,
    pub rewards: Vec<Reward>,
}

#[derive(Debug)]
pub struct AmmPoolLiquidityPosition {
    pub id: Bytes,
    pub owner: Address,
    pub liquidity: U256,
    pub direct: Option<bool>,
    pub lower_tick: Option<I256>,
    pub upper_tick: Option<I256>,
}

#[derive(Debug)]
pub struct LiquityV2DebtPosition {
    pub id: Bytes,
    pub owner: Address,
    pub debt: U256,
}

#[derive(Debug)]
pub struct LiquityV2CollateralPosition {
    pub id: Bytes,
    pub owner: Address,
    pub token_address: Address,
    pub deposited: U256,
}

#[derive(Debug)]
pub enum UpdatedPositions {
    AmmPoolLiquidity(Vec<AmmPoolLiquidityPosition>),
    LiquityV2Debt(Vec<LiquityV2DebtPosition>),
    LiquityV2Collateral(Vec<LiquityV2CollateralPosition>),
}

#[derive(Debug, PartialEq)]
pub struct PointAssignment {
    pub account: Address,
    pub amount: U256,
}

#[derive(Debug)]
pub enum UpdatedDistributions {
    Rewards(Vec<RewardAssignment>),
    Points(Vec<PointAssignment>),
}

#[derive(Debug)]
pub struct UpdateRewardAssignmentsParams {
    pub token_addresses: Vec<FixedBytes<20>>,
    pub accounts: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

#[derive(Debug)]
pub struct UpdateAmmPoolLiquidityPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub liquidities: Vec<U256>,
    pub directs: Vec<Option<bool>>,
    pub lower_ticks: Vec<Option<I256>>,
    pub upper_ticks: Vec<Option<I256>>,
}

#[derive(Debug)]
pub struct UpdateLiquityV2DebtPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub debts: Vec<U256>,
}

#[derive(Debug)]
pub struct UpdateLiquityV2CollateralPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub token_addresses: Vec<FixedBytes<20>>,
    pub depositeds: Vec<U256>,
}

#[derive(Debug)]
pub struct UpdateClaimsParams {
    pub accounts: Vec<FixedBytes<20>>,
    pub token_addresses: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

#[derive(Debug, PartialEq)]
pub struct KpiMeasurement {
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub percentage: f64,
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

#[derive(Error, Debug)]
pub enum UpdateSnapshotError {
    #[error("Could not get database connection")]
    Connect(#[source] deadpool_postgres::PoolError),
    #[error("Could not initiate database transaction")]
    Transaction(#[source] tokio_postgres::Error),
    #[error("Could not update claims into the database")]
    UpdateClaims(#[source] tokio_postgres::Error),
    #[error("Could not update Merkle tree into the database")]
    UpdateMerkleTree(#[source] tokio_postgres::Error),
    #[error("Could not update the campaign into the database")]
    UpdateCampaign(#[source] tokio_postgres::Error),
    #[error("Could not delete the reward assignments from the database")]
    DeleteRewardAssignments(#[source] tokio_postgres::Error),
    #[error("Could not commit the update transaction to the database")]
    Commit(#[source] tokio_postgres::Error),
}

impl Db {
    pub async fn get_measurable_campaigns(
        &self,
        chain_id: i32,
        measurement_time: NaiveDateTime,
    ) -> Result<Vec<MeasurableCampaign>, ReadDbError> {
        // from this query we explicitly exclude points based
        // campaigns since they can't have an attached goal
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    p.address AS pool_address,
                    s.body -> 'kpi' AS kpi_specification
                FROM campaigns c
                    JOIN amm_pools p ON c.chain_id = p.chain_id
                        AND c.id = p.campaign_id
                    LEFT JOIN points po ON c.chain_id = po.chain_id
                        AND c.id = po.campaign_id
                    JOIN specifications s ON c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.chain_id = $1
                    AND c.valid = TRUE
                    AND po.amount IS NULL
                    AND c.from <= $2
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)
                    AND s.body IS NOT NULL
                    AND s.body ->> 'kpi' IS NOT NULL",
                &[
                    (&chain_id, Type::INT4),
                    (&measurement_time, Type::TIMESTAMP),
                ],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            campaigns.push(MeasurableCampaign {
                // TODO: once other measurable campaign types are actually implemented, make
                // this dynamic
                target: MeasurableCampaignTarget::AmmPoolTvl(Address(
                    row.try_get("pool_address").map_err(ReadDbError::Extract)?,
                )),
                kpi_specification: row
                    .try_get("kpi_specification")
                    .map_err(ReadDbError::Extract)?,
            })
        }

        Ok(campaigns)
    }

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
                    p.amm,
                    p.dex,
                    p.address AS pool_address,
                    p.tick,
                    lv2debt.brand AS liquity_v2_debt_brand,
                    lv2debt.collaterals AS liquity_v2_debt_collaterals,
                    lv2collateral.brand AS liquity_v2_collateral_brand,
                    lv2collateral.collaterals AS liquity_v2_collateral_collaterals,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount,
                    po.amount AS points_amount,
                    s.body AS specification
                FROM campaigns c
                    LEFT JOIN amm_pools p ON c.chain_id = p.chain_id
                        AND c.id = p.campaign_id
                    LEFT JOIN liquity_v2_debt_targets lv2debt ON c.chain_id = lv2debt.chain_id
                        AND c.id = lv2debt.campaign_id
                    LEFT JOIN liquity_v2_collateral_targets lv2collateral ON c.chain_id = lv2collateral.chain_id
                        AND c.id = lv2collateral.campaign_id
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
                    let pool_address: Option<FixedBytes<20>> = row
                        .try_get("pool_address")
                        .map_err(GetProcessableCampaignsError::Extract)?;
                    let liquity_v2_debt_brand: Option<String> = row
                        .try_get("liquity_v2_debt_brand")
                        .map_err(GetProcessableCampaignsError::Extract)?;
                    let liquity_v2_collateral_brand: Option<String> = row
                        .try_get("liquity_v2_collateral_brand")
                        .map_err(GetProcessableCampaignsError::Extract)?;

                    let target = if let Some(pool_address) = pool_address {
                        ProcessableCampaignTarget::AmmPoolLiquidity(AmmPool {
                            address: Address(pool_address),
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
                    } else if let Some(liquity_v2_debt_brand) = liquity_v2_debt_brand {
                        let raw_collaterals: Vec<FixedBytes<20>> = row
                            .try_get("liquity_v2_debt_collaterals")
                            .map_err(GetProcessableCampaignsError::Extract)?;

                        ProcessableCampaignTarget::LiquityV2Debt(LiquityV2Target {
                            brand: liquity_v2_debt_brand,
                            collaterals: raw_collaterals.into_iter().map(Address).collect(),
                        })
                    } else if let Some(liquity_v2_collateral_brand) = liquity_v2_collateral_brand {
                        let raw_collaterals: Vec<FixedBytes<20>> = row
                            .try_get("liquity_v2_collateral_collaterals")
                            .map_err(GetProcessableCampaignsError::Extract)?;

                        ProcessableCampaignTarget::LiquityV2Collateral(LiquityV2Target {
                            brand: liquity_v2_collateral_brand,
                            collaterals: raw_collaterals.into_iter().map(Address).collect(),
                        })
                    } else {
                        return Err(GetProcessableCampaignsError::NoGoal(id));
                    };

                    let specification: Option<metrom_commons::types::specification::Specification> =
                        row.try_get("specification")
                            .map_err(GetProcessableCampaignsError::Extract)?;

                    let distributables = if let Some(points) = points {
                        ProcessableCampaignDistributables::Points(points)
                    } else if let Some(reward) = reward {
                        ProcessableCampaignDistributables::Rewards(vec![reward])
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
                        ProcessableCampaignDistributables::Rewards(ref mut rewards) => {
                            rewards.push(reward)
                        }
                        ProcessableCampaignDistributables::Points(_) => {
                            return Err(GetProcessableCampaignsError::NoReward(id))
                        }
                    };
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn get_snapshottable_campaigns(
        &self,
        chain_id: i32,
    ) -> Result<Vec<SnapshottableCampaign>, ReadDbError> {
        // from this query we explicitly exclude points based
        // campaigns since they aren't snapshotted on-chain
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT 
                    c.id,
                    c.valid,
                    c.to,
                    c.updated_at,
                    c.created_at,
                    r.token_address AS reward_address,
                    r.amount AS reward_amount
                FROM campaigns c
                    JOIN rewards r on c.chain_id = r.chain_id
                        AND c.id = r.campaign_id
                WHERE c.chain_id = $1
                    AND (
                           (c.valid = TRUE AND c.updated_at IS NOT NULL AND (c.snapshotted_at IS NULL OR c.snapshotted_at < c.to))
                        OR (c.valid = FALSE AND c.snapshotted_at IS NULL)
                    )",
                &[(&chain_id, Type::INT4)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id").map_err(ReadDbError::Extract)?;

            let reward = Reward {
                token_address: Address(
                    row.try_get("reward_address")
                        .map_err(ReadDbError::Extract)?,
                ),
                amount: row.try_get("reward_amount").map_err(ReadDbError::Extract)?,
            };

            let entry = campaigns.entry(id);
            match entry {
                Entry::Vacant(entry) => {
                    entry.insert(SnapshottableCampaign {
                        id,
                        valid: row.try_get("valid").map_err(ReadDbError::Extract)?,
                        to: row.try_get("to").map_err(ReadDbError::Extract)?,
                        created_at: row.try_get("created_at").map_err(ReadDbError::Extract)?,
                        updated_at: row.try_get("updated_at").map_err(ReadDbError::Extract)?,
                        rewards: vec![reward],
                    });
                }
                Entry::Occupied(entry) => {
                    entry.into_mut().rewards.push(reward);
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn get_campaign_amm_pool_liquidity_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<AmmPoolLiquidityPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    direct,
                    liquidity,
                    lower_tick,
                    upper_tick
                FROM amm_pool_liquidity_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(AmmPoolLiquidityPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                liquidity: row.try_get("liquidity").map_err(ReadDbError::Extract)?,
                direct: row.try_get("direct").map_err(ReadDbError::Extract)?,
                lower_tick: row.try_get("lower_tick").map_err(ReadDbError::Extract)?,
                upper_tick: row.try_get("upper_tick").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_liquity_v2_debt_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<LiquityV2DebtPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    debt
                FROM liquity_v2_debt_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(LiquityV2DebtPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                debt: row.try_get("debt").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_liquity_v2_collateral_positions(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<LiquityV2CollateralPosition>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT
                    id,
                    owner,
                    token_address,
                    deposited
                FROM liquity_v2_collateral_positions
                WHERE chain_id = $1
                    AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut positions = vec![];
        for row in rows.into_iter() {
            let id: Vec<u8> = row.try_get("id").map_err(ReadDbError::Extract)?;
            positions.push(LiquityV2CollateralPosition {
                id: id.into(),
                owner: Address(row.try_get("owner").map_err(ReadDbError::Extract)?),
                token_address: Address(row.try_get("token_address").map_err(ReadDbError::Extract)?),
                deposited: row.try_get("deposited").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(positions)
    }

    pub async fn get_campaign_reward_assignments(
        &self,
        chain_id: i32,
        campaign_id: B256,
    ) -> Result<Vec<RewardAssignment>, ReadDbError> {
        let rows = self
            .0
            .get()
            .await
            .map_err(ReadDbError::Connect)?
            .query_typed(
                "SELECT token_address, account, amount FROM reward_assignments WHERE chain_id = $1 AND campaign_id = $2",
                &[(&chain_id, Type::INT4), (&campaign_id, Type::BYTEA)],
            )
            .await
            .map_err(ReadDbError::Fetch)?;

        let mut reward_assignments = vec![];
        for row in rows.into_iter() {
            reward_assignments.push(RewardAssignment {
                token_address: Address(row.try_get("token_address").map_err(ReadDbError::Extract)?),
                account: Address(row.try_get("account").map_err(ReadDbError::Extract)?),
                amount: row.try_get("amount").map_err(ReadDbError::Extract)?,
            })
        }

        Ok(reward_assignments)
    }

    pub async fn save_processed_campaign(
        &self,
        chain_id: i32,
        updated_campaign: ProcessableCampaign,
        updated_distributions: UpdatedDistributions,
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
            UpdatedDistributions::Rewards(assignments) => {
                for updates in assignments.chunks(RECORDS_CHUNK_SIZE) {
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
            UpdatedDistributions::Points(assignments) => {
                for updates in assignments.chunks(RECORDS_CHUNK_SIZE) {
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

        match updated_positions {
            UpdatedPositions::AmmPoolLiquidity(updated_positions) => {
                for updates in updated_positions.chunks(RECORDS_CHUNK_SIZE) {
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
            UpdatedPositions::LiquityV2Debt(updated_positions) => {
                for updates in updated_positions.chunks(RECORDS_CHUNK_SIZE) {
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
                for updates in updated_positions.chunks(RECORDS_CHUNK_SIZE) {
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
            ProcessableCampaignTarget::AmmPoolLiquidity(amm_pool) => {
                transaction
                    .execute(
                        "UPDATE amm_pools SET tick = $1 WHERE chain_id = $2 AND campaign_id = $3",
                        &[&amm_pool.tick, &chain_id, &updated_campaign.id],
                    )
                    .await
                    .map_err(SaveProcessedCampaignsError::UpdateCampaign)?;
            }
            ProcessableCampaignTarget::LiquityV2Debt(_)
            | ProcessableCampaignTarget::LiquityV2Collateral(_) => {}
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

    pub async fn update_snapshot(
        &self,
        chain_id: i32,
        snapshot_time: NaiveDateTime,
        updated_campaign: SnapshottableCampaign,
        reward_assignments: Vec<RewardAssignment>,
        merkle_tree: Option<MerkleTree>,
    ) -> Result<(), UpdateSnapshotError> {
        let mut client = self.0.get().await.map_err(UpdateSnapshotError::Connect)?;
        let transaction = client
            .transaction()
            .await
            .map_err(UpdateSnapshotError::Transaction)?;

        for updates in reward_assignments.chunks(RECORDS_CHUNK_SIZE) {
            let params = updates.iter().fold(
                UpdateClaimsParams {
                    accounts: vec![],
                    token_addresses: vec![],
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
                    "INSERT INTO claims(
                        chain_id,
                        campaign_id,
                        token_address,
                        account,
                        amount
                    )
                    SELECT 
                        $1,
                        $2,
                        token_address,
                        account,
                        amount
                    FROM UNNEST(
                        $3::BYTEA[],
                        $4::BYTEA[],
                        $5::NUMERIC[]
                    ) AS t(
                        token_address,
                        account,
                        amount
                    )
                    ON CONFLICT (
                        chain_id,
                        campaign_id,
                        token_address,
                        account
                    )
                    DO UPDATE
                    SET amount = EXCLUDED.amount",
                    &[
                        &chain_id,
                        &updated_campaign.id,
                        &params.token_addresses,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .await
                .map_err(UpdateSnapshotError::UpdateClaims)?;
        }

        if let Some(merkle_tree) = merkle_tree {
            transaction
                .execute(
                    "INSERT INTO merkle_trees (
                        chain_id,
                        campaign_id,
                        leaves
                    ) VALUES (
                        $1,
                        $2,
                        $3
                    ) ON CONFLICT (
                        chain_id,
                        campaign_id
                    ) DO UPDATE
                    SET leaves = EXCLUDED.leaves",
                    &[&chain_id, &updated_campaign.id, &merkle_tree],
                )
                .await
                .map_err(UpdateSnapshotError::UpdateMerkleTree)?;
        }

        transaction
            .execute(
                "UPDATE campaigns SET snapshotted_at = $1 WHERE chain_id = $2 AND id = $3",
                &[&snapshot_time, &chain_id, &updated_campaign.id],
            )
            .await
            .map_err(UpdateSnapshotError::UpdateCampaign)?;

        if updated_campaign
            .updated_at
            .is_some_and(|updated_at| updated_at == updated_campaign.to)
        {
            // the campaign was finalized, we can AT LEAST remove the reward
            // assignments

            transaction
                .execute(
                    "DELETE FROM reward_assignments WHERE chain_id = $1 AND campaign_id = $2",
                    &[&chain_id, &updated_campaign.id],
                )
                .await
                .map_err(UpdateSnapshotError::DeleteRewardAssignments)?;
        }

        transaction
            .commit()
            .await
            .map_err(UpdateSnapshotError::Commit)?;

        Ok(())
    }
}
