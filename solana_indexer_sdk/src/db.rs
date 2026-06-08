use alloy::primitives::U64;
use chrono::{NaiveDateTime, Utc};
use deadpool_postgres::Client;

use crate::utils::native_u64_to_wrapped_u64;

pub async fn latest_indexed_slot(client: &Client, chain_id: i32) -> anyhow::Result<Option<u64>> {
    let maybe_row = client
        .query_opt(
            "SELECT last_success_slot FROM checkpoints WHERE chain_id = $1",
            &[&chain_id],
        )
        .await?;
    Ok(match maybe_row {
        Some(row) => {
            let slot: U64 = row.try_get("last_success_slot")?;
            Some(slot.try_into().unwrap())
        }
        None => None,
    })
}

pub async fn upsert_checkpoint(
    client: &Client,
    chain_id: i32,
    slot: u64,
    timestamp: NaiveDateTime,
) -> anyhow::Result<()> {
    client
        .execute(
            "INSERT INTO checkpoints(
                chain_id, last_success_slot, last_updated, last_success_timestamp
            ) VALUES ($1, $2, $3, $4)
            ON CONFLICT (chain_id) DO UPDATE SET
                last_success_slot = GREATEST(checkpoints.last_success_slot, EXCLUDED.last_success_slot),
                last_updated = EXCLUDED.last_updated,
                last_success_timestamp = GREATEST(checkpoints.last_success_timestamp, EXCLUDED.last_success_timestamp)",
            &[
                &chain_id,
                &native_u64_to_wrapped_u64(slot)?,
                &Utc::now().naive_utc(),
                &timestamp,
            ],
        )
        .await?;
    Ok(())
}
