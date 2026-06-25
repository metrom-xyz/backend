use chrono::NaiveDateTime;
use metrom_commons::types::BlockNumberAndTimestamp;

use super::Db;

impl Db {
    #[allow(unused)]
    pub async fn write_block(
        &self,
        chain_id: i32,
        number: i64,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<()> {
        self.0
            .get()
            .await?
            .execute(
                "INSERT INTO blocks(chain_type, chain_id, number, timestamp)
                VALUES ('svm', $1, $2, $3)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &number, &timestamp],
            )
            .await?;
        Ok(())
    }

    #[allow(unused)]
    pub async fn prune_blocks(
        &self,
        chain_id: i32,
        older_than: NaiveDateTime,
    ) -> anyhow::Result<u64> {
        Ok(self
            .0
            .get()
            .await?
            .execute(
                "DELETE FROM blocks
                WHERE chain_type = 'svm' AND chain_id = $1 AND timestamp < $2",
                &[&chain_id, &older_than],
            )
            .await?)
    }

    #[allow(unused)]
    pub async fn read_block_at_or_before(
        &self,
        chain_id: i32,
        timestamp: NaiveDateTime,
    ) -> anyhow::Result<Option<BlockNumberAndTimestamp>> {
        let row = self
            .0
            .get()
            .await?
            .query_opt(
                "SELECT number, timestamp
                FROM blocks
                WHERE chain_type = 'svm' AND chain_id = $1 AND timestamp <= $2
                ORDER BY timestamp DESC
                LIMIT 1",
                &[&chain_id, &timestamp],
            )
            .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        Ok(Some(BlockNumberAndTimestamp {
            number: row.try_get("number")?,
            timestamp: row.try_get("timestamp")?,
        }))
    }
}
