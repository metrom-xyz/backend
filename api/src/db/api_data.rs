use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::{B256, U256};
use chrono::NaiveDateTime;
use metrom_commons::types::{
    address::Address, campaign_target::CampaignTarget, chain_type::ChainType,
    specification::Specification,
};

use super::Db;

#[derive(Debug)]
pub struct MeasurableReward {
    pub asset: Address,
    pub amount: U256,
    pub remaining: U256,
}

#[derive(Debug)]
pub struct MeasurableFixedPoints {
    pub amount: U256,
    pub remaining: U256,
}

#[derive(Debug)]
pub enum MeasurableDistributables {
    Rewards(Vec<MeasurableReward>),
    FixedPoints(MeasurableFixedPoints),
}

#[derive(Debug)]
pub struct ApiMeasurableCampaign {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub distributables: MeasurableDistributables,
    pub target: CampaignTarget,
    pub specification: Option<Specification>,
}

pub struct ApiDataBundle {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: B256,
    pub apr: Option<f64>,
    pub usd_tvl: f64,
    pub daily_usd_rewards: Option<f64>,
    pub daily_points_per_1k: Option<f64>,
    pub distributable_usd_prices: HashMap<Address, f64>,
}

impl Db {
    pub async fn get_api_measurable_campaigns(&self) -> anyhow::Result<Vec<ApiMeasurableCampaign>> {
        let rows = self
            .metronome
            .get()
            .await?
            .query_typed(
                "SELECT
                    c.chain_type,
                    c.chain_id,
                    c.id,
                    c.from,
                    c.to,
                    t.body AS target,
                    d.asset AS distributable_asset,
                    d.amount AS distributable_amount,
                    d.remaining AS distributable_remaining,
                    s.body AS specification
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    LEFT JOIN distributables d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                    LEFT JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.valid = TRUE
                    AND c.to >= NOW()",
                &[],
            )
            .await?;

        let mut campaigns: HashMap<(ChainType, i32, B256), ApiMeasurableCampaign> = HashMap::new();
        for row in rows.into_iter() {
            let chain_type: ChainType = row.try_get("chain_type")?;
            let chain_id: i32 = row.try_get("chain_id")?;
            let id = row.try_get("id")?;
            let asset: Address = row.try_get("distributable_asset")?;

            match campaigns.entry((chain_type, chain_id, id)) {
                Entry::Vacant(entry) => {
                    entry.insert(ApiMeasurableCampaign {
                        chain_type,
                        chain_id,
                        id,
                        from: row.try_get("from")?,
                        to: row.try_get("to")?,
                        target: row.try_get("target")?,
                        distributables: if !asset.is_zero() {
                            MeasurableDistributables::Rewards(vec![MeasurableReward {
                                asset,
                                amount: row.try_get("distributable_amount")?,
                                remaining: row.try_get("distributable_remaining")?,
                            }])
                        } else {
                            MeasurableDistributables::FixedPoints(MeasurableFixedPoints {
                                amount: row.try_get("distributable_amount")?,
                                remaining: row.try_get("distributable_remaining")?,
                            })
                        },
                        specification: row.try_get("specification")?,
                    });
                }
                Entry::Occupied(entry) => {
                    // The points table is in a 1:1 relationship with the campaigns table,
                    // so if we arrive here it must be that we're dealing with a rewards
                    // campaign, as it means that multiple rows for a single campaign id were
                    // returned from the database (due to the join with the distributables table).
                    // That's why we throw if an address is present in the distributable, as that
                    // indicates a rewards distributable, which we don't expect here.
                    if let MeasurableDistributables::Rewards(ref mut rewards) =
                        entry.into_mut().distributables
                    {
                        rewards.push(MeasurableReward {
                            asset: row.try_get("distributable_asset")?,
                            amount: row.try_get("distributable_amount")?,
                            remaining: row.try_get("distributable_remaining")?,
                        })
                    } else {
                        anyhow::bail!("Multiple rows returned for points campaign with id {id}")
                    }
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn store_api_data(&self, bundles: Vec<ApiDataBundle>) -> anyhow::Result<()> {
        #[derive(Default)]
        struct ApiDataParams {
            chain_types: Vec<ChainType>,
            chain_ids: Vec<i32>,
            ids: Vec<B256>,
            aprs: Vec<Option<f64>>,
            usd_tvls: Vec<f64>,
            daily_usd_rewards: Vec<Option<f64>>,
            daily_points_per_1ks: Vec<Option<f64>>,
        }

        #[derive(Default)]
        struct DistributableUsdPriceParams {
            chain_types: Vec<ChainType>,
            chain_ids: Vec<i32>,
            campaign_ids: Vec<B256>,
            assets: Vec<Address>,
            usd_prices: Vec<f64>,
        }

        let mut api_data_params = ApiDataParams::default();
        let mut distributable_usd_prices_params = DistributableUsdPriceParams::default();
        for bundle in bundles {
            api_data_params.chain_types.push(bundle.chain_type);
            api_data_params.chain_ids.push(bundle.chain_id);
            api_data_params.ids.push(bundle.id);
            api_data_params.aprs.push(bundle.apr);
            api_data_params.usd_tvls.push(bundle.usd_tvl);
            api_data_params
                .daily_usd_rewards
                .push(bundle.daily_usd_rewards);
            api_data_params
                .daily_points_per_1ks
                .push(bundle.daily_points_per_1k);

            for (asset, usd_price) in bundle.distributable_usd_prices {
                distributable_usd_prices_params
                    .chain_types
                    .push(bundle.chain_type);
                distributable_usd_prices_params
                    .chain_ids
                    .push(bundle.chain_id);
                distributable_usd_prices_params.campaign_ids.push(bundle.id);
                distributable_usd_prices_params.assets.push(asset);
                distributable_usd_prices_params.usd_prices.push(usd_price);
            }
        }

        let mut connection = self.metronome.get().await?;
        let transaction = connection.transaction().await?;

        transaction
            .execute(
                "INSERT INTO api_data(chain_type, chain_id, campaign_id, apr, usd_tvl, daily_usd_rewards, daily_points_per_1k)
                SELECT chain_type, chain_id, campaign_id, apr, usd_tvl, daily_usd_rewards, daily_points_per_1k
                FROM UNNEST (
                    $1::VARCHAR[],
                    $2::INTEGER[],
                    $3::BYTEA[],
                    $4::DOUBLE PRECISION[],
                    $5::DOUBLE PRECISION[],
                    $6::DOUBLE PRECISION[],
                    $7::DOUBLE PRECISION[]
                )
                AS t(chain_type, chain_id, campaign_id, apr, usd_tvl, daily_usd_rewards, daily_points_per_1k)",
                &[
                    &api_data_params.chain_types,
                    &api_data_params.chain_ids,
                    &api_data_params.ids,
                    &api_data_params.aprs,
                    &api_data_params.usd_tvls,
                    &api_data_params.daily_usd_rewards,
                    &api_data_params.daily_points_per_1ks
                ],
            )
            .await?;

        transaction
            .execute(
                "INSERT INTO distributable_usd_prices(chain_type, chain_id, campaign_id, asset, usd_price)
                SELECT chain_type, chain_id, campaign_id, asset, usd_price
                FROM UNNEST ($1::VARCHAR[], $2::INTEGER[], $3::BYTEA[], $4::BYTEA[], $5::DOUBLE PRECISION[])
                AS t(chain_type, chain_id, campaign_id, asset, usd_price)",
                &[
                    &distributable_usd_prices_params.chain_types,
                    &distributable_usd_prices_params.chain_ids,
                    &distributable_usd_prices_params.campaign_ids,
                    &distributable_usd_prices_params.assets,
                    &distributable_usd_prices_params.usd_prices
                ],
            )
            .await?;

        transaction.commit().await?;

        // REFRESH MATERIALIZED VIEW CONCURRENTLY cannot run inside a
        // transaction; it also requires a unique index on the matview, which
        // migration 2026-05-21-104500_index_latest_api_data_materialized_views
        // provides. Concurrent refresh takes only SHARE UPDATE EXCLUSIVE,
        // so readers of the matview are not blocked while it rebuilds.
        connection
            .execute(
                "REFRESH MATERIALIZED VIEW CONCURRENTLY latest_api_datas",
                &[],
            )
            .await?;

        connection
            .execute(
                "REFRESH MATERIALIZED VIEW CONCURRENTLY latest_usd_tvl_per_group",
                &[],
            )
            .await?;

        Ok(())
    }
}
