use chrono::NaiveDateTime;
use metrom_commons::types::chain_type::ChainType;
use tokio_postgres::types::Type;
use tracing::Instrument;

use crate::{
    db::Db,
    types::campaigns::{MeasurableCampaign, MeasurableTarget},
};

impl Db {
    pub async fn get_measurable_campaigns(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measurement_time: NaiveDateTime,
    ) -> anyhow::Result<Vec<MeasurableCampaign>> {
        // from this query we explicitly exclude points based
        // campaigns since they can't have an attached goal
        let rows = self
            .0
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT
                    p.id AS pool_id,
                    s.body -> 'kpi' AS kpi_specification
                FROM campaigns c
                    JOIN amm_pools p ON c.chain_id = p.chain_id
                        AND c.id = p.campaign_id
                    LEFT JOIN points po ON c.chain_id = po.chain_id
                        AND c.id = po.campaign_id
                    JOIN specifications s ON c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.valid = TRUE
                    AND po.amount IS NULL
                    AND c.from <= $3
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)
                    AND s.body IS NOT NULL
                    AND s.body ->> 'kpi' IS NOT NULL",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&measurement_time, Type::TIMESTAMP),
                ],
            )
            .in_current_span()
            .await?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            campaigns.push(MeasurableCampaign {
                // TODO: once other measurable campaign types are actually implemented, make
                // this dynamic
                target: MeasurableTarget::AmmPoolTvl(row.try_get("pool_id")?),
                kpi_specification: row.try_get("kpi_specification")?,
            })
        }

        Ok(campaigns)
    }
}
