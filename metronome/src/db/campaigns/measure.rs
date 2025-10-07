use chrono::NaiveDateTime;
use metrom_commons::types::chain_type::ChainType;
use tokio_postgres::types::Type;

use crate::{db::Db, types::campaigns::MeasurableBundle};

impl Db {
    pub async fn get_measurable_bundles(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        measurement_time: NaiveDateTime,
    ) -> anyhow::Result<Vec<MeasurableBundle>> {
        // from this query we explicitly exclude points based
        // campaigns since they can't have an attached goal
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    t.body AS target,
                    s.body -> 'kpi' AS kpi_specification
                FROM campaigns c
                    JOIN campaign_targets t ON c.chain_type = t.chain_type
                        AND c.chain_id = t.chain_id
                        AND c.id = t.campaign_id
                    JOIN distributables d ON c.chain_type = d.chain_type
                        AND c.chain_id = d.chain_id
                        AND c.id = d.campaign_id
                        AND d.asset IS NOT NULL
                    JOIN specifications s ON c.chain_type = s.chain_type
                        AND c.chain_id = s.chain_id
                        AND c.id = s.campaign_id
                        AND s.body IS NOT NULL
                        AND s.body ->> 'kpi' IS NOT NULL
                WHERE c.chain_type = $1
                    AND c.chain_id = $2
                    AND c.valid = TRUE
                    AND c.from <= $3
                    AND (c.updated_at IS NULL OR c.updated_at < c.to)",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&measurement_time, Type::TIMESTAMP),
                ],
            )
            .await?;

        let mut campaigns = vec![];
        for row in rows.into_iter() {
            campaigns.push(MeasurableBundle {
                target: row.try_get("target")?,
                kpi_specification: row.try_get("kpi_specification")?,
            })
        }

        Ok(campaigns)
    }
}
