use std::collections::{hash_map::Entry, HashMap};

use alloy::primitives::{Address, FixedBytes, B256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Transaction;
use metrom_commons::types::{
    campaign_kind::CampaignKind,
    liquity_v2::LiquityV2Target,
    positions::{
        ConcentratedAmmPoolLiquidityPositions, FullRangeAmmPoolLiquidityPositions,
        LiquityV2DebtPositions,
    },
};
use tokio_postgres::{types::Type, Row};
use tracing::Instrument;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    db::{Db, UpdatedPositions},
    types::campaigns::{
        Distributions, KpiMeasurement, ProcessableAmmPool, ProcessableCampaign,
        ProcessableDistributables, ProcessableTarget, Reward,
    },
};

struct UpdateRewardAssignmentsParams {
    pub token_addresses: Vec<FixedBytes<20>>,
    pub accounts: Vec<FixedBytes<20>>,
    pub amounts: Vec<U256>,
}

struct UpdateConcentratedAmmPoolLiquidityPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub lower_ticks: Vec<i32>,
    pub upper_ticks: Vec<i32>,
    pub liquidities: Vec<U256>,
    pub alm_strategy_ids: Vec<Option<&'a [u8]>>,
}

struct UpdateAlmStrategyPositionsParams<'a> {
    pub owners: Vec<FixedBytes<20>>,
    pub liquidities: Vec<U256>,
    pub strategy_ids: Vec<&'a [u8]>,
}

struct UpdateFullRangeAmmPoolLiquidityPositionsParams {
    pub owners: Vec<FixedBytes<20>>,
    pub liquidities: Vec<U256>,
}

struct UpdateLiquityV2DebtPositionsParams<'a> {
    pub ids: Vec<&'a [u8]>,
    pub owners: Vec<FixedBytes<20>>,
    pub debts: Vec<U256>,
}

impl Db {
    pub async fn get_processable_campaigns(
        &self,
        chain_id: i32,
        update_time: &NaiveDateTime,
    ) -> anyhow::Result<Vec<ProcessableCampaign>> {
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT 
                    c.id,
                    c.from,
                    c.to,
                    c.updated_at,
                    c.kind,
                    p.amm,
                    p.dex,
                    p.id AS pool_id,
                    p.tick,
                    p.sqrt_price_x96,
                    l.brand AS lv2t_brand,
                    l.collateral_address AS lv2t_collateral_address,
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
            .in_current_span()
            .await?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id")?;

            let points: Option<U256> = row.try_get("points_amount")?;

            let reward = if let Some(address) =
                row.try_get::<_, Option<FixedBytes<20>>>("reward_address")?
            {
                Some(Reward {
                    token_address: Address(address),
                    amount: row.try_get("reward_amount")?,
                })
            } else {
                None
            };

            let entry = campaigns.entry(id);
            match entry {
                Entry::Vacant(entry) => {
                    let target = match row.try_get("kind")? {
                        CampaignKind::AmmPoolLiquidity => {
                            ProcessableTarget::AmmPoolLiquidity(ProcessableAmmPool {
                                id: row.try_get("pool_id")?,
                                amm: row.try_get("amm")?,
                                dex: row.try_get("dex")?,
                                tick: row.try_get("tick")?,
                                sqrt_price_x96: row.try_get("sqrt_price_x96")?,
                            })
                        }
                        CampaignKind::LiquityV2Debt => {
                            ProcessableTarget::LiquityV2Debt(decode_liquity_v2_target(&row)?)
                        }
                        CampaignKind::LiquityV2StabilityPool => {
                            ProcessableTarget::LiquityV2StabilityPool(decode_liquity_v2_target(
                                &row,
                            )?)
                        }
                    };

                    let specification: Option<metrom_commons::types::specification::Specification> =
                        row.try_get("specification")?;

                    let distributables = if let Some(points) = points {
                        ProcessableDistributables::Points(points)
                    } else if let Some(reward) = reward {
                        ProcessableDistributables::Rewards(vec![reward])
                    } else {
                        anyhow::bail!(
                            "No points nor rewards are attached to the campaign with id {id}"
                        );
                    };

                    entry.insert(ProcessableCampaign {
                        id,
                        from: row.try_get("from")?,
                        to: row.try_get("to")?,
                        target,
                        specification,
                        updated_at: row.try_get("updated_at")?,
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
                    let reward = reward.with_context(|| {
                        format!("Row with no reward returned for rewards campaign with id {id}")
                    })?;
                    match entry.into_mut().distributables {
                        ProcessableDistributables::Rewards(ref mut rewards) => rewards.push(reward),
                        ProcessableDistributables::Points(_) => {
                            anyhow::bail!("Unexpected row with reward returned for points campaign with id {id}");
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
    ) -> anyhow::Result<()> {
        let mut client = self.0.get().in_current_span().await?;
        let transaction = client.transaction().in_current_span().await?;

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
                        .in_current_span().await.context("Could not update reward assignments")?;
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
                        .in_current_span()
                        .await
                        .context("Could not update point assignments")?;
                }
            }
        }

        match updated_positions {
            UpdatedPositions::ConcentratedAmmPoolLiquidity(positions) => {
                update_concentrated_amm_pool_liquidity_positions(
                    &transaction,
                    chain_id,
                    updated_campaign.id,
                    positions,
                )
                .in_current_span()
                .await?;
            }
            UpdatedPositions::FullRangeAmmPoolLiquidity(positions) => {
                update_full_range_amm_pool_liquidity_positions(
                    &transaction,
                    chain_id,
                    updated_campaign.id,
                    positions,
                )
                .in_current_span()
                .await?;
            }
            UpdatedPositions::LiquityV2Debt(positions)
            | UpdatedPositions::LiquityV2StabilityPool(positions) => {
                update_liquity_v2_debt_positions(
                    &transaction,
                    chain_id,
                    updated_campaign.id,
                    positions,
                )
                .in_current_span()
                .await
                .context("Could not update Liquity v2 debt positions")?;
            }
        }

        let updated_at = updated_campaign.updated_at;

        match updated_campaign.target {
            ProcessableTarget::AmmPoolLiquidity(amm_pool) => {
                transaction
                    .execute(
                        "UPDATE amm_pools SET tick = $1, sqrt_price_x96 = $2 WHERE chain_id = $3 AND campaign_id = $4",
                        &[&amm_pool.tick, &amm_pool.sqrt_price_x96, &chain_id, &updated_campaign.id],
                    )
                    .in_current_span()
                    .await
                    .context("Could not update AMM pool")?;
            }
            ProcessableTarget::LiquityV2Debt(_) | ProcessableTarget::LiquityV2StabilityPool(_) => {}
        }

        transaction
            .execute(
                "UPDATE campaigns SET updated_at = $1 WHERE chain_id = $2 AND id = $3",
                &[&updated_at, &chain_id, &updated_campaign.id],
            )
            .in_current_span()
            .await
            .context("Could not update campaign")?;

        if let Some(kpi_reward_distribution) = kpi_reward_distribution {
            transaction.execute(
                "INSERT INTO kpi_measurements(chain_id, campaign_id, \"from\", \"to\", \"percentage\") VALUES ($1, $2, $3, $4, $5)",
                &[&chain_id, &updated_campaign.id, &kpi_reward_distribution.from, &kpi_reward_distribution.to, &kpi_reward_distribution.percentage],
            )
            .in_current_span().await.context("Could not update KPI measurements")?;
        }

        transaction.commit().in_current_span().await?;

        Ok(())
    }
}

async fn update_concentrated_amm_pool_liquidity_positions(
    transaction: &Transaction<'_>,
    chain_id: i32,
    campaign_id: B256,
    positions: ConcentratedAmmPoolLiquidityPositions,
) -> anyhow::Result<()> {
    let (concentrated_positions, alm_strategy_positions) = positions.finalize();

    for updates in concentrated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        let params = updates.iter().fold(
            UpdateConcentratedAmmPoolLiquidityPositionsParams {
                ids: vec![],
                owners: vec![],
                lower_ticks: vec![],
                upper_ticks: vec![],
                liquidities: vec![],
                alm_strategy_ids: vec![],
            },
            |mut acc, position| {
                acc.ids.push(&position.id);
                acc.owners.push(position.owner.0);
                acc.lower_ticks.push(position.lower_tick);
                acc.upper_ticks.push(position.upper_tick);
                acc.liquidities.push(position.liquidity);
                acc.alm_strategy_ids
                    .push(position.alm_strategy_id.as_ref().map(|id| &*id.0));

                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO concentrated_amm_pool_liquidity_positions(
                    chain_id,
                    campaign_id,
                    id,
                    owner,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    alm_strategy_id
                )
                SELECT 
                    $1,
                    $2,
                    id,
                    owner,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    alm_strategy_id
                FROM UNNEST (
                    $3::BYTEA[],
                    $4::BYTEA[],
                    $5::INTEGER[],
                    $6::INTEGER[],
                    $7::NUMERIC[],
                    $8::BYTEA[]
                ) AS t(
                    id,
                    owner,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    alm_strategy_id
                )
                ON CONFLICT (
                    chain_id,
                    campaign_id,
                    id
                )
                DO UPDATE
                SET
                    liquidity = EXCLUDED.liquidity,
                    owner = EXCLUDED.owner,
                    alm_strategy_id = EXCLUDED.alm_strategy_id",
                &[
                    &chain_id,
                    &campaign_id,
                    &params.ids,
                    &params.owners,
                    &params.lower_ticks,
                    &params.upper_ticks,
                    &params.liquidities,
                    &params.alm_strategy_ids,
                ],
            )
            .in_current_span()
            .await?;
    }

    for updates in alm_strategy_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        let params = updates.iter().fold(
            UpdateAlmStrategyPositionsParams {
                owners: vec![],
                liquidities: vec![],
                strategy_ids: vec![],
            },
            |mut acc, position| {
                acc.owners.push(position.owner.0);
                acc.liquidities.push(position.liquidity);
                acc.strategy_ids.push(&*position.strategy_id.0);

                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO alm_strategy_positions(
                    chain_id,
                    campaign_id,
                    owner,
                    liquidity,
                    strategy_id
                )
                SELECT 
                    $1,
                    $2,
                    owner,
                    liquidity,
                    strategy_id
                FROM UNNEST (
                    $3::BYTEA[],
                    $4::NUMERIC[],
                    $5::BYTEA[]
                ) AS t(
                    owner,
                    liquidity,
                    strategy_id
                )
                ON CONFLICT (
                    chain_id,
                    campaign_id,
                    owner
                )
                DO UPDATE
                SET
                    liquidity = EXCLUDED.liquidity,
                    owner = EXCLUDED.owner,
                    strategy_id = EXCLUDED.strategy_id",
                &[
                    &chain_id,
                    &campaign_id,
                    &params.owners,
                    &params.liquidities,
                    &params.strategy_ids,
                ],
            )
            .in_current_span()
            .await?;
    }

    Ok(())
}

async fn update_full_range_amm_pool_liquidity_positions(
    transaction: &Transaction<'_>,
    chain_id: i32,
    campaign_id: B256,
    positions: FullRangeAmmPoolLiquidityPositions,
) -> anyhow::Result<()> {
    for updates in positions.finalize().chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        let params = updates.iter().fold(
            UpdateFullRangeAmmPoolLiquidityPositionsParams {
                owners: vec![],
                liquidities: vec![],
            },
            |mut acc, position| {
                acc.owners.push(position.owner.0);
                acc.liquidities.push(position.liquidity);
                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO full_range_amm_pool_liquidity_positions(
                    chain_id,
                    campaign_id,
                    owner,
                    liquidity
                )
                SELECT $1, $2, owner, liquidity
                FROM UNNEST ($3::BYTEA[], $4::NUMERIC[]) AS t(owner, liquidity)
                ON CONFLICT (chain_id, campaign_id, owner)
                DO UPDATE
                SET liquidity = EXCLUDED.liquidity, owner = EXCLUDED.owner",
                &[&chain_id, &campaign_id, &params.owners, &params.liquidities],
            )
            .in_current_span()
            .await?;
    }

    Ok(())
}

async fn update_liquity_v2_debt_positions(
    transaction: &Transaction<'_>,
    chain_id: i32,
    campaign_id: B256,
    positions: LiquityV2DebtPositions,
) -> anyhow::Result<()> {
    for updates in positions.finalize().chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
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
                    &campaign_id,
                    &params.ids,
                    &params.owners,
                    &params.debts,
                ],
            )
            .in_current_span()
            .await?;
    }

    Ok(())
}

fn decode_liquity_v2_target(row: &Row) -> anyhow::Result<LiquityV2Target> {
    Ok(LiquityV2Target {
        brand: row.try_get("lv2t_brand")?,
        collateral_address: Address(row.try_get("lv2t_collateral_address")?),
    })
}
