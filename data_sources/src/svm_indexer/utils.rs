use anyhow::Context;
use chrono::NaiveDateTime;
use deadpool_postgres::Pool;

pub async fn check_indexer_ready(
    chain_id: i32,
    pool: &Pool,
    timestamp: NaiveDateTime,
) -> anyhow::Result<bool> {
    let last_success_timestamp: Option<NaiveDateTime> = pool
        .get()
        .await?
        .query_one(
            "SELECT last_success_timestamp FROM checkpoints WHERE chain_id = $1",
            &[&chain_id],
        )
        .await
        .with_context(|| {
            format!("Could not fetch last success timestamp for chain with id {chain_id}",)
        })?
        .try_get("last_success_timestamp")?;

    Ok(last_success_timestamp
        .is_some_and(|last_success_timestamp| last_success_timestamp >= timestamp))
}
