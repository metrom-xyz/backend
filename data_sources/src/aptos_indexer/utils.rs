use alloy::primitives::U64;
use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;
use tracing::Instrument;

pub fn wrapped_u64_to_native(value: U64) -> u64 {
    value.try_into().unwrap() // should be safe to unwrap
}

pub async fn check_indexer_ready(
    chain_id: i32,
    pool: &Pool,
    timestamp: NaiveDateTime,
) -> anyhow::Result<bool> {
    let last_success_timestamp: Option<NaiveDateTime> = pool
        .get()
        .in_current_span()
        .await?
        .query_one(
            "SELECT last_success_timestamp FROM checkpoints WHERE chain_id = $1",
            &[&chain_id],
        )
        .in_current_span()
        .await
        .with_context(|| {
            format!("Could not fetch last success timestamp for chain with id {chain_id}",)
        })?
        .try_get("last_success_timestamp")?;

    Ok(last_success_timestamp
        .is_some_and(|last_success_timestamp| last_success_timestamp >= timestamp))
}
