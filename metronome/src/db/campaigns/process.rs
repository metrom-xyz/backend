use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::{B256, I256, U256};
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Transaction;
use metrom_commons::types::{
    address::Address,
    campaign_kind::CampaignKind,
    chain_type::ChainType,
    distributable::Distributable,
    positions::{
        BaseWeightedPositions, BridgedWeightedPositions, ConcentratedAmmPoolLiquidityPositions,
        TokenizedVaultPosition,
    },
};
use tokio_postgres::types::Type;

use crate::{
    constants::DB_MAX_RECORDS_CHUNK_SIZE,
    db::Db,
    types::campaigns::{Campaign, ProcessableBundle, ProcessedBundle, UpdatedPositions},
};

/// Lets `get_processable_bundles` restrict the returned bundles to a subset
/// of campaign kinds. Used by the per-kind cron override mechanism: the base
/// processing task excludes the overridden kinds, and each override task
/// includes only its own kind.
#[derive(Debug, Clone)]
pub enum KindFilter {
    IncludeOnly(CampaignKind),
    Exclude(Vec<CampaignKind>),
}

impl Db {
    pub async fn get_processable_bundles(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        update_time: &NaiveDateTime,
        kind_filter: Option<KindFilter>,
    ) -> anyhow::Result<Vec<ProcessableBundle>> {
        let (include_only, exclude) = match kind_filter {
            Some(KindFilter::IncludeOnly(kinds)) => (Some(kinds), None),
            Some(KindFilter::Exclude(kinds)) => (None, Some(kinds)),
            None => (None, None),
        };

        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    c.id,
                    c.from,
                    c.to,
                    c.updated_at,
                    t.body AS target,
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    d.remaining AS distributable_remaining,
                    s.body AS specification
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    JOIN distributables d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    LEFT JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.valid = TRUE
                    AND c.from <= $3
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)
                    AND ($4::INTEGER IS NULL OR c.kind = $4)
                    AND ($5::INTEGER[] IS NULL OR c.kind <> ALL($5))",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&update_time, Type::TIMESTAMP),
                    (&include_only, Type::INT4),
                    (&exclude, Type::INT4_ARRAY),
                ],
            )
            .await?;

        let mut campaigns = HashMap::new();
        for row in rows.into_iter() {
            let id = row.try_get("id")?;

            let distributable = Distributable {
                asset: row.try_get("distributable_asset")?,
                amount: row.try_get("distributable_amount")?,
                remaining: row.try_get("distributable_remaining")?,
            };

            let entry = campaigns.entry(id);
            match entry {
                Entry::Vacant(entry) => {
                    let target = row.try_get("target")?;

                    let specification: Option<metrom_commons::types::specification::Specification> =
                        row.try_get("specification")?;

                    entry.insert(ProcessableBundle {
                        campaign: Campaign {
                            id,
                            from: row.try_get("from")?,
                            to: row.try_get("to")?,
                            specification,
                            updated_at: row.try_get("updated_at")?,
                            distributables: vec![distributable],
                        },
                        target,
                    });
                }
                Entry::Occupied(entry) => {
                    // The points table is in a 1:1 relationship with the campaigns table,
                    // so if we arrive here it must be that we're dealing with a rewards
                    // campaign, as it means that multiple rows for a single campaign id were
                    // returned from the database (due to the join with the distributables table).
                    // That's why we throw if an address is present in the distributable, as that
                    // indicates a rewards distributable, which we don't expect here.
                    if distributable.asset.is_zero() {
                        anyhow::bail!("Multiple rows returned for points campaign with id {id}")
                    }
                    entry.into_mut().campaign.distributables.push(distributable);
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn save_processed_bundle(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        processed_bundle: ProcessedBundle,
    ) -> anyhow::Result<()> {
        let ProcessedBundle {
            campaign,
            target,
            assignments,
            positions,
            additional_whitelist,
            additional_blacklist,
            kpi_measurement,
        } = processed_bundle;

        let mut client = self.0.get().await?;
        let transaction = client.transaction().await?;

        for chunk in assignments.chunks(DB_MAX_RECORDS_CHUNK_SIZE) {
            struct UpdateAssignmentsParams {
                pub assets: Vec<Option<Address>>,
                pub accounts: Vec<Address>,
                pub amounts: Vec<U256>,
            }

            let params = chunk.iter().fold(
                UpdateAssignmentsParams {
                    assets: vec![],
                    accounts: vec![],
                    amounts: vec![],
                },
                |mut acc, update| {
                    acc.assets.push(update.asset);
                    acc.accounts.push(update.account);
                    acc.amounts.push(update.amount);

                    acc
                },
            );

            transaction
                .execute(
                    "INSERT INTO assignments(chain_type, chain_id, campaign_id, asset, account, amount)
                    SELECT $1, $2, $3, asset, account, amount
                    FROM UNNEST($4::BYTEA[], $5::BYTEA[], $6::NUMERIC[])
                    AS t(asset, account, amount)
                    ON CONFLICT (chain_type, chain_id, campaign_id, asset, account)
                    DO UPDATE
                    SET amount = assignments.amount + EXCLUDED.amount",
                    &[
                        &chain_type,
                        &chain_id,
                        &campaign.id,
                        &params.assets,
                        &params.accounts,
                        &params.amounts,
                    ],
                )
                .await
                .context("Could not update assignments")?;
        }

        match positions {
            UpdatedPositions::ConcentratedAmmPoolLiquidity(positions) => {
                update_concentrated_amm_pool_liquidity_positions(
                    &transaction,
                    chain_type,
                    chain_id,
                    campaign.id,
                    positions,
                )
                .await?;
            }
            UpdatedPositions::BaseWeighted(positions) => {
                update_base_weighted_positions(
                    &transaction,
                    chain_type,
                    chain_id,
                    campaign.id,
                    positions,
                )
                .await?;
            }
            UpdatedPositions::BridgedWeighted(positions) => {
                update_bridged_weighted_positions(
                    &transaction,
                    chain_type,
                    chain_id,
                    campaign.id,
                    positions,
                )
                .await?;
            }
        }

        if let Some(target) = target {
            transaction
                .execute(
                    "UPDATE campaign_targets
                    SET body = $1
                    WHERE chain_type = $2 AND chain_id = $3 AND campaign_id = $4",
                    &[&target, &chain_type, &chain_id, &campaign.id],
                )
                .await
                .with_context(|| {
                    format!(
                        "Could not update target for campaign with id {}",
                        campaign.id
                    )
                })?;
        }

        update_additional_whitelists_and_blacklists(
            &transaction,
            chain_type,
            chain_id,
            campaign.id,
            additional_whitelist,
            additional_blacklist,
        )
        .await
        .with_context(|| {
            format!(
                "Could not update additional whitelist and blacklist for campaign with id {}",
                campaign.id
            )
        })?;

        #[derive(Default)]
        struct UpdateDistributablesParams {
            pub assets: Vec<Address>,
            pub remainings: Vec<U256>,
        }

        let mut update_distributables_params = UpdateDistributablesParams::default();
        for distributable in campaign.distributables {
            update_distributables_params
                .assets
                .push(distributable.asset);
            update_distributables_params
                .remainings
                .push(distributable.remaining);
        }

        transaction
            .execute(
                "UPDATE distributables d
                    SET remaining = u.remaining
                FROM UNNEST($1::BYTEA[], $2::NUMERIC[])
                    AS u(asset, remaining)
                WHERE d.chain_type = $3
                    AND d.chain_id = $4
                    AND d.campaign_id = $5
                    AND d.asset = u.asset",
                &[
                    &update_distributables_params.assets,
                    &update_distributables_params.remainings,
                    &chain_type,
                    &chain_id,
                    &campaign.id,
                ],
            )
            .await
            .context("Could not update distributables")?;

        transaction
            .execute(
                "UPDATE campaigns SET \"to\" = $1, updated_at = $2 WHERE chain_type = $3 AND chain_id = $4 AND id = $5",
                &[&campaign.to, &campaign.updated_at, &chain_type, &chain_id, &campaign.id],
            )
            .await
            .with_context(|| format!("Could not update campaign with id {}", campaign.id))?;

        if let Some(kpi_measurement) = kpi_measurement {
            transaction.execute(
                "INSERT INTO kpi_measurements(chain_type, chain_id, campaign_id, \"from\", \"to\", \"percentage\") VALUES ($1, $2, $3, $4, $5, $6)",
                &[&chain_type, &chain_id, &campaign.id, &kpi_measurement.from, &kpi_measurement.to, &kpi_measurement.percentage],
            )
            .await.with_context(|| format!("Could not update KPI measurements for campaign with id {}", campaign.id))?;
        }

        transaction.commit().await?;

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
                    owner,
                    vault_id
                )
                DO UPDATE
                SET
                    shares = EXCLUDED.shares,
                    owner = EXCLUDED.owner",
                &[
                    &chain_type,
                    &chain_id,
                    &campaign_id,
                    &params.owners,
                    &params.shares,
                    &params.vault_ids,
                ],
            )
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
                .await?;
        }
    }

    Ok(())
}
