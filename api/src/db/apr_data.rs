use std::collections::{HashMap, hash_map::Entry};

use alloy::primitives::B256;
use chrono::NaiveDateTime;
use metrom_commons::types::{
    campaign_target::CampaignTarget, chain_type::ChainType, distributable::Distributable,
    specification::Specification,
};

use super::Db;

pub struct AprMeasurableCampaign {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: B256,
    pub from: NaiveDateTime,
    pub to: NaiveDateTime,
    pub distributables: Vec<Distributable>,
    pub target: CampaignTarget,
    pub specification: Option<Specification>,
}

pub struct AprDataBundle {
    pub chain_type: ChainType,
    pub chain_id: i32,
    pub id: B256,
    pub apr: f64,
    pub usd_tvl: f64,
}

impl Db {
    pub async fn get_apr_measurable_campaigns(&self) -> anyhow::Result<Vec<AprMeasurableCampaign>> {
        let rows = self
            .0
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
                WHERE c.valid = TRUE
                    AND c.to >= NOW()",
                &[],
            )
            .await?;

        let mut campaigns: HashMap<(ChainType, i32, B256), AprMeasurableCampaign> = HashMap::new();
        for row in rows.into_iter() {
            let chain_type: ChainType = row.try_get("chain_type")?;
            let chain_id: i32 = row.try_get("chain_id")?;
            let id = row.try_get("id")?;

            let distributable = Distributable {
                amount: row.try_get("distributable_amount")?,
                asset: row.try_get("distributable_asset")?,
            };

            match campaigns.entry((chain_type, chain_id, id)) {
                Entry::Vacant(entry) => {
                    entry.insert(AprMeasurableCampaign {
                        chain_type,
                        chain_id,
                        id,
                        from: row.try_get("from")?,
                        to: row.try_get("to")?,
                        target: row.try_get("target")?,
                        distributables: vec![distributable],
                        specification: row.try_get("specification")?,
                    });
                }
                Entry::Occupied(entry) => {
                    entry.into_mut().distributables.push(distributable);
                }
            };
        }

        Ok(campaigns.into_values().collect())
    }

    pub async fn store_apr_data(&self, bundles: Vec<AprDataBundle>) -> anyhow::Result<()> {
        #[derive(Default)]
        struct Params {
            chain_types: Vec<ChainType>,
            chain_ids: Vec<i32>,
            ids: Vec<B256>,
            usd_tvls: Vec<f64>,
            aprs: Vec<f64>,
        }

        let mut params = Params::default();
        for bundle in bundles {
            params.chain_types.push(bundle.chain_type);
            params.chain_ids.push(bundle.chain_id);
            params.ids.push(bundle.id);
            params.usd_tvls.push(bundle.usd_tvl);
            params.aprs.push(bundle.apr);
        }

        self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO apr_data(chain_type, chain_id, campaign_id, usd_tvl, apr)
                SELECT chain_type, chain_id, campaign_id, usd_tvl, apr
                FROM UNNEST ($1::VARCHAR[], $2::INTEGER[], $3::BYTEA[], $4::DOUBLE PRECISION[], $5::DOUBLE PRECISION[])
                AS t(chain_type, chain_id, campaign_id, usd_tvl, apr)",
                &[&params.chain_types, &params.chain_ids, &params.ids, &params.usd_tvls, &params.aprs],
            )
            .await?;

        Ok(())
    }
}
