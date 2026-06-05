use anyhow::Context;
use chrono::{DateTime, NaiveDateTime};
use deadpool_postgres::Pool;

pub async fn check_indexer_ready(pool: &Pool, timestamp: NaiveDateTime) -> anyhow::Result<bool> {
    let row = pool
        .get()
        .await?
        .query_opt(
            "SELECT timestamp_ms_hi_inclusive FROM watermarks WHERE pipeline = 'sui_metrom'",
            &[],
        )
        .await
        .context("Could not fetch Sui indexer watermark")?;

    let Some(row) = row else {
        return Ok(false);
    };

    let last_indexed_ms: i64 = row.try_get("timestamp_ms_hi_inclusive")?;
    let last_indexed = DateTime::from_timestamp_millis(last_indexed_ms)
        .context("Indexer watermark timestamp out of range")?
        .naive_utc();

    Ok(last_indexed >= timestamp)
}
