use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::{B256, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Transaction;
use metrom_commons::types::{
    aave_v3::{AaveV3BridgeAndSupplyTarget, AaveV3Target},
    address::Address,
    campaign_kind::CampaignKind,
    chain_type::ChainType,
    gmx_v1::GmxV1Target,
    hold_fungible_asset::HoldFungibleAssetTarget,
    liquity_v2::LiquityV2Target,
    positions::{
        BaseWeightedPositions, BridgedWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
        TokenizedVaultPosition,
    },
};
use tokio_postgres::{Row, types::Type};
use tracing::Instrument;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    db::{Db, UpdatedPositions},
    types::campaigns::{
        Distributions, KpiMeasurement, ProcessableAmmPool, ProcessableCampaign,
        ProcessableDistributables, ProcessableTarget, Reward,
    },
};

impl Db {
    pub async fn get_processable_campaigns(
        &self,
        chain_type: ChainType,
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
                    r.token_address AS reward_address,
                    r.amount AS reward_amount,
                    po.amount AS points_amount,
                    s.body AS specification
                FROM campaigns c
                    LEFT JOIN amm_pools p ON c.chain_type = p.chain_type
                        AND c.chain_id = p.chain_id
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
                    LEFT JOIN rewards r ON c.chain_type = r.chain_type
                        AND c.chain_id = r.chain_id
                        AND c.id = r.campaign_id
                    LEFT JOIN points po ON c.chain_type = po.chain_type
                        AND c.chain_id = po.chain_id
                        AND c.id = po.campaign_id
                    LEFT JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.valid = TRUE
                    AND c.from <= $3
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&update_time, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id")?;

            let points: Option<U256> = row.try_get("points_amount")?;

            let reward =
                if let Some(address) = row.try_get::<_, Option<Address>>("reward_address")? {
                    Some(Reward {
                        token_address: address,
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
                            ProcessableTarget::AmmPoolLiquidity(decode_processable_amm_pool(&row)?)
                        }
                        CampaignKind::LiquityV2Debt => {
                            ProcessableTarget::LiquityV2Debt(decode_liquity_v2_target(&row)?)
                        }
                        CampaignKind::LiquityV2StabilityPool => {
                            ProcessableTarget::LiquityV2StabilityPool(decode_liquity_v2_target(
                                &row,
                            )?)
                        }
                        CampaignKind::GmxV1Liquidity => {
                            ProcessableTarget::GmxV1Liquidity(decode_gmx_v1_target(&row)?)
                        }
                        CampaignKind::Test => ProcessableTarget::Empty,
                        CampaignKind::AaveV3Supply => {
                            ProcessableTarget::AaveV3Supply(decode_aave_v3_target(&row)?)
                        }
                        CampaignKind::AaveV3Borrow => {
                            ProcessableTarget::AaveV3Borrow(decode_aave_v3_target(&row)?)
                        }
                        CampaignKind::AaveV3NetSupply => {
                            ProcessableTarget::AaveV3NetSupply(decode_aave_v3_target(&row)?)
                        }
                        CampaignKind::AaveV3BridgeAndSupply => {
                            ProcessableTarget::AaveV3BridgeAndSupply(AaveV3BridgeAndSupplyTarget {
                                bridge_brand: row.try_get("abs_bridge_brand")?,
                                aave_v3_brand: row.try_get("abs_aave_v3_brand")?,
                                aave_v3_market: row.try_get("abs_aave_v3_market_address")?,
                                aave_v3_collateral: row
                                    .try_get("abs_aave_v3_collateral_address")?,
                                boosting_factor: row.try_get("abs_boosting_factor")?,
                            })
                        }
                        CampaignKind::JumperWhitelistedAmmPoolLiquidity => {
                            ProcessableTarget::JumperWhitelistedAmmPoolLiquidity(
                                decode_processable_amm_pool(&row)?,
                            )
                        }
                        CampaignKind::HoldFungibleAsset => {
                            ProcessableTarget::HoldFungibleAsset(decode_hold_fungible_asset(&row)?)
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
                            anyhow::bail!(
                                "Unexpected row with reward returned for points campaign with id {id}"
                            );
                        }
                    };
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn save_processed_campaign(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        updated_campaign: ProcessableCampaign,
        updated_distributions: Distributions,
        updated_positions: UpdatedPositions,
        updated_additional_whitelist: Option<Vec<Address>>,
        updated_additional_blacklist: Option<Vec<Address>>,
        kpi_reward_distribution: Option<KpiMeasurement>,
    ) -> anyhow::Result<()> {
        let mut client = self.0.get().in_current_span().await?;
        let transaction = client.transaction().in_current_span().await?;

        match updated_distributions {
            Distributions::Rewards(assignments) => {
                for updates in assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
                    struct UpdateRewardAssignmentsParams {
                        pub token_addresses: Vec<Address>,
                        pub accounts: Vec<Address>,
                        pub amounts: Vec<U256>,
                    }

                    let params = updates.iter().fold(
                        UpdateRewardAssignmentsParams {
                            token_addresses: vec![],
                            accounts: vec![],
                            amounts: vec![],
                        },
                        |mut acc, update| {
                            acc.token_addresses.push(update.token_address);
                            acc.accounts.push(update.account);
                            acc.amounts.push(update.amount);

                            acc
                        },
                    );

                    transaction
                        .execute(
                            "INSERT INTO reward_assignments(chain_type, chain_id, campaign_id, token_address, account, amount)
                            SELECT $1, $2, $3, token_address, account, amount
                            FROM UNNEST($4::BYTEA[], $5::BYTEA[], $6::NUMERIC[])
                            AS t(token_address, account, amount)
                            ON CONFLICT (chain_type, chain_id, campaign_id, account, token_address)
                            DO UPDATE
                            SET amount = reward_assignments.amount + EXCLUDED.amount",
                            &[
                                &chain_type,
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
                        acc.0.push(update.account);
                        acc.1.push(update.amount);
                        acc
                    });

                    transaction
                        .execute(
                            "INSERT INTO point_assignments(chain_type, chain_id, campaign_id, account, amount)
                            SELECT $1, $2, $3, account, amount
                            FROM UNNEST($4::BYTEA[], $5::NUMERIC[])
                            AS t(account, amount)
                            ON CONFLICT (chain_type, chain_id, campaign_id, account)
                            DO UPDATE
                            SET amount = point_assignments.amount + EXCLUDED.amount",
                            &[
                                &chain_type,
                                &chain_id,
                                &updated_campaign.id,
                                &params.0,
                                &params.1,
                            ],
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
                    chain_type,
                    chain_id,
                    updated_campaign.id,
                    positions,
                )
                .in_current_span()
                .await?;
            }
            UpdatedPositions::BaseWeighted(positions) => {
                update_base_weighted_positions(
                    &transaction,
                    chain_type,
                    chain_id,
                    updated_campaign.id,
                    positions,
                )
                .in_current_span()
                .await?;
            }
            UpdatedPositions::BridgedWeighted(positions) => {
                update_bridged_weighted_positions(
                    &transaction,
                    chain_type,
                    chain_id,
                    updated_campaign.id,
                    positions,
                )
                .in_current_span()
                .await?;
            }
        }

        let updated_at = updated_campaign.updated_at;

        match updated_campaign.target {
            ProcessableTarget::AmmPoolLiquidity(amm_pool)
            | ProcessableTarget::JumperWhitelistedAmmPoolLiquidity(amm_pool) => {
                transaction
                    .execute(
                        "UPDATE amm_pools SET tick = $1, sqrt_price_x96 = $2
                        WHERE chain_type = $3::VARCHAR AND chain_id = $4 AND campaign_id = $5 AND id = $6",
                        &[
                            &amm_pool.tick,
                            &amm_pool.sqrt_price_x96,
                            &chain_type,
                            &chain_id,
                            &updated_campaign.id,
                            &amm_pool.id,
                        ],
                    )
                    .in_current_span()
                    .await
                    .context("Could not update AMM pool")?;
            }
            ProcessableTarget::LiquityV2Debt(_)
            | ProcessableTarget::LiquityV2StabilityPool(_)
            | ProcessableTarget::GmxV1Liquidity(_)
            | ProcessableTarget::Empty
            | ProcessableTarget::AaveV3Supply(_)
            | ProcessableTarget::AaveV3Borrow(_)
            | ProcessableTarget::AaveV3NetSupply(_)
            | ProcessableTarget::AaveV3BridgeAndSupply(_)
            | ProcessableTarget::HoldFungibleAsset(_) => {}
        }

        update_additional_whitelists_and_blacklists(
            &transaction,
            chain_type,
            chain_id,
            updated_campaign.id,
            updated_additional_whitelist,
            updated_additional_blacklist,
        )
        .await
        .context("Could not update additional whitelist and blacklist")?;

        transaction
            .execute(
                "UPDATE campaigns SET updated_at = $1 WHERE chain_type = $2 AND chain_id = $3 AND id = $4",
                &[&updated_at, &chain_type, &chain_id, &updated_campaign.id],
            )
            .in_current_span()
            .await
            .context("Could not update campaign")?;

        if let Some(kpi_reward_distribution) = kpi_reward_distribution {
            transaction.execute(
                "INSERT INTO kpi_measurements(chain_type, chain_id, campaign_id, \"from\", \"to\", \"percentage\") VALUES ($1, $2, $3, $4, $5, $6)",
                &[&chain_type, &chain_id, &updated_campaign.id, &kpi_reward_distribution.from, &kpi_reward_distribution.to, &kpi_reward_distribution.percentage],
            )
            .in_current_span().await.context("Could not update KPI measurements")?;
        }

        transaction.commit().in_current_span().await?;

        Ok(())
    }
}

async fn update_concentrated_amm_pool_liquidity_positions(
    transaction: &Transaction<'_>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    positions: ConcentratedAmmPoolLiquidityPositions,
) -> anyhow::Result<()> {
    let (concentrated_positions, tokenized_vault_positions) = positions.finalize();

    for updates in concentrated_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        struct UpdateConcentratedAmmPoolLiquidityPositionsParams<'a> {
            pub ids: Vec<&'a [u8]>,
            pub owners: Vec<Address>,
            pub lower_ticks: Vec<i32>,
            pub upper_ticks: Vec<i32>,
            pub liquidities: Vec<U256>,
            pub tokenized_vault_ids: Vec<Option<&'a [u8]>>,
        }

        let params = updates.iter().fold(
            UpdateConcentratedAmmPoolLiquidityPositionsParams {
                ids: vec![],
                owners: vec![],
                lower_ticks: vec![],
                upper_ticks: vec![],
                liquidities: vec![],
                tokenized_vault_ids: vec![],
            },
            |mut acc, position| {
                acc.ids.push(&position.id);
                acc.owners.push(position.owner);
                acc.lower_ticks.push(position.lower_tick);
                acc.upper_ticks.push(position.upper_tick);
                acc.liquidities.push(position.liquidity);
                acc.tokenized_vault_ids
                    .push(position.tokenized_vault_id.as_ref().map(|id| &*id.0));

                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO concentrated_amm_pool_liquidity_positions(
                    chain_type,
                    chain_id,
                    campaign_id,
                    id,
                    owner,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    tokenized_vault_id
                )
                SELECT 
                    $1,
                    $2,
                    $3,
                    id,
                    owner,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    tokenized_vault_id
                FROM UNNEST (
                    $4::BYTEA[],
                    $5::BYTEA[],
                    $6::INTEGER[],
                    $7::INTEGER[],
                    $8::NUMERIC[],
                    $9::BYTEA[]
                ) AS t(
                    id,
                    owner,
                    lower_tick,
                    upper_tick,
                    liquidity,
                    tokenized_vault_id
                )
                ON CONFLICT (
                    chain_type,
                    chain_id,
                    campaign_id,
                    id
                )
                DO UPDATE
                SET
                    liquidity = EXCLUDED.liquidity,
                    owner = EXCLUDED.owner,
                    tokenized_vault_id = EXCLUDED.tokenized_vault_id",
                &[
                    &chain_type,
                    &chain_id,
                    &campaign_id,
                    &params.ids,
                    &params.owners,
                    &params.lower_ticks,
                    &params.upper_ticks,
                    &params.liquidities,
                    &params.tokenized_vault_ids,
                ],
            )
            .in_current_span()
            .await?;
    }

    update_tokenized_vault_positions(
        transaction,
        chain_type,
        chain_id,
        campaign_id,
        tokenized_vault_positions,
    )
    .await?;

    Ok(())
}

async fn update_base_weighted_positions(
    transaction: &Transaction<'_>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    positions: BaseWeightedPositions,
) -> anyhow::Result<()> {
    let (base_positions, tokenized_vault_positions) = positions.finalize();

    for updates in base_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        struct UpdateBaseWeightedPositionsParams<'a> {
            pub ids: Vec<&'a [u8]>,
            pub owners: Vec<Address>,
            pub weights: Vec<I256>,
        }

        let params = updates.iter().fold(
            UpdateBaseWeightedPositionsParams {
                ids: vec![],
                owners: vec![],
                weights: vec![],
            },
            |mut acc, position| {
                acc.ids.push(&*position.id);
                acc.owners.push(position.owner);
                acc.weights.push(position.weight());
                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO base_weighted_positions(
                    chain_type,
                    chain_id,
                    campaign_id,
                    id,
                    owner,
                    weight
                )
                SELECT $1, $2, $3, id, owner, weight
                FROM UNNEST ($4::BYTEA[], $5::BYTEA[], $6::NUMERIC[]) AS t(id, owner, weight)
                ON CONFLICT (chain_type, chain_id, campaign_id, id)
                DO UPDATE
                SET weight = EXCLUDED.weight, owner = EXCLUDED.owner",
                &[
                    &chain_type,
                    &chain_id,
                    &campaign_id,
                    &params.ids,
                    &params.owners,
                    &params.weights,
                ],
            )
            .in_current_span()
            .await?;
    }

    update_tokenized_vault_positions(
        transaction,
        chain_type,
        chain_id,
        campaign_id,
        tokenized_vault_positions,
    )
    .await?;

    Ok(())
}

async fn update_bridged_weighted_positions(
    transaction: &Transaction<'_>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    positions: BridgedWeightedPositions,
) -> anyhow::Result<()> {
    let (base_positions, tokenized_vault_positions) = positions.finalize();

    for updates in base_positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        struct UpdateBridgedWeightedPositionsParams<'a> {
            pub ids: Vec<&'a [u8]>,
            pub owners: Vec<Address>,
            pub net_bridgeds: Vec<I256>,
            pub bridged_weights: Vec<I256>,
            pub base_weights: Vec<I256>,
        }

        let params = updates.iter().fold(
            UpdateBridgedWeightedPositionsParams {
                ids: vec![],
                owners: vec![],
                net_bridgeds: vec![],
                bridged_weights: vec![],
                base_weights: vec![],
            },
            |mut acc, position| {
                acc.ids.push(&*position.id);
                acc.owners.push(position.owner);
                acc.net_bridgeds.push(position.net_bridged);
                acc.bridged_weights.push(position.bridged_weight);
                acc.base_weights.push(position.base_weight);
                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO bridged_weighted_positions(
                    chain_type,
                    chain_id,
                    campaign_id,
                    id,
                    owner,
                    net_bridged,
                    bridged_weight,
                    base_weight
                )
                SELECT $1, $2, $3, id, owner, net_bridged, bridged_weight, base_weight
                FROM UNNEST ($4::BYTEA[], $5::BYTEA[], $6::NUMERIC[], $7::NUMERIC[], $8::NUMERIC[])
                AS t(id, owner, net_bridged, bridged_weight, base_weight)
                ON CONFLICT (chain_type, chain_id, campaign_id, id)
                DO UPDATE
                SET
                    owner = EXCLUDED.owner,
                    net_bridged = EXCLUDED.net_bridged,
                    bridged_weight = EXCLUDED.bridged_weight,
                    base_weight = EXCLUDED.base_weight",
                &[
                    &chain_type,
                    &chain_id,
                    &campaign_id,
                    &params.ids,
                    &params.owners,
                    &params.net_bridgeds,
                    &params.bridged_weights,
                    &params.base_weights,
                ],
            )
            .in_current_span()
            .await?;
    }

    update_tokenized_vault_positions(
        transaction,
        chain_type,
        chain_id,
        campaign_id,
        tokenized_vault_positions,
    )
    .await?;

    Ok(())
}

async fn update_tokenized_vault_positions(
    transaction: &Transaction<'_>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    positions: Vec<TokenizedVaultPosition>,
) -> anyhow::Result<()> {
    for updates in positions.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
        struct UpdateTokenizedVaultPositionsParams<'a> {
            pub owners: Vec<Address>,
            pub shares: Vec<U256>,
            pub vault_ids: Vec<&'a [u8]>,
        }

        let params = updates.iter().fold(
            UpdateTokenizedVaultPositionsParams {
                owners: vec![],
                shares: vec![],
                vault_ids: vec![],
            },
            |mut acc, position| {
                acc.owners.push(position.owner);
                acc.shares.push(position.shares);
                acc.vault_ids.push(&*position.vault_id.0);

                acc
            },
        );

        transaction
            .execute(
                "INSERT INTO tokenized_vault_positions(
                    chain_type,
                    chain_id,
                    campaign_id,
                    owner,
                    shares,
                    vault_id
                )
                SELECT 
                    $1,
                    $2,
                    $3,
                    owner,
                    shares,
                    vault_id
                FROM UNNEST (
                    $4::BYTEA[],
                    $5::NUMERIC[],
                    $6::BYTEA[]
                ) AS t(
                    owner,
                    shares,
                    vault_id
                )
                ON CONFLICT (
                    chain_type,
                    chain_id,
                    campaign_id,
                    owner
                )
                DO UPDATE
                SET
                    shares = EXCLUDED.shares,
                    owner = EXCLUDED.owner,
                    vault_id = EXCLUDED.vault_id",
                &[
                    &chain_type,
                    &chain_id,
                    &campaign_id,
                    &params.owners,
                    &params.shares,
                    &params.vault_ids,
                ],
            )
            .in_current_span()
            .await?;
    }

    Ok(())
}

async fn update_additional_whitelists_and_blacklists(
    transaction: &Transaction<'_>,
    chain_type: ChainType,
    chain_id: i32,
    campaign_id: B256,
    additional_whitelist: Option<Vec<Address>>,
    additional_blacklist: Option<Vec<Address>>,
) -> anyhow::Result<()> {
    if let Some(additional_whitelist) = additional_whitelist {
        for updates in additional_whitelist.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            transaction
                .execute(
                    "INSERT INTO additional_whitelists(chain_type, chain_id, campaign_id, account)
                    SELECT $1, $2, $3, UNNEST($4::BYTEA[])
                    ON CONFLICT (chain_type, chain_id, campaign_id, account)
                    DO NOTHING",
                    &[&chain_type, &chain_id, &campaign_id, &updates],
                )
                .in_current_span()
                .await?;
        }
    }

    if let Some(additional_blacklist) = additional_blacklist {
        for updates in additional_blacklist.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            transaction
                .execute(
                    "INSERT INTO additional_blacklists(chain_type, chain_id, campaign_id, account)
                        SELECT $1, $2, $3, UNNEST($4::BYTEA[])
                        ON CONFLICT (chain_type, chain_id, campaign_id, account)
                        DO NOTHING",
                    &[&chain_type, &chain_id, &campaign_id, &updates],
                )
                .in_current_span()
                .await?;
        }
    }

    Ok(())
}

fn decode_processable_amm_pool(row: &Row) -> anyhow::Result<ProcessableAmmPool> {
    Ok(ProcessableAmmPool {
        id: row.try_get("pool_id")?,
        amm: row.try_get("amm")?,
        dex: row.try_get("dex")?,
        tick: row.try_get("tick")?,
        sqrt_price_x96: row.try_get("sqrt_price_x96")?,
    })
}

fn decode_liquity_v2_target(row: &Row) -> anyhow::Result<LiquityV2Target> {
    Ok(LiquityV2Target {
        brand: row.try_get("lv2t_brand")?,
        collateral_address: row.try_get("lv2t_collateral_address")?,
    })
}

fn decode_gmx_v1_target(row: &Row) -> anyhow::Result<GmxV1Target> {
    Ok(GmxV1Target {
        brand: row.try_get("gv1t_brand")?,
    })
}

fn decode_aave_v3_target(row: &Row) -> anyhow::Result<AaveV3Target> {
    Ok(AaveV3Target {
        brand: row.try_get("av3_brand")?,
        market: row.try_get("av3_market_address")?,
        collateral: row.try_get("av3_collateral_address")?,
    })
}

fn decode_hold_fungible_asset(row: &Row) -> anyhow::Result<HoldFungibleAssetTarget> {
    Ok(HoldFungibleAssetTarget {
        asset_address: row.try_get("hft_asset_address")?,
        staking_asset_addresses: row.try_get("hft_staking_asset_addresses")?,
    })
}
