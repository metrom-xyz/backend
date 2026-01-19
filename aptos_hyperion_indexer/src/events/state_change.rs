use anyhow::Context;
use aptos_indexer_processor_sdk::aptos_protos::transaction::v1::write_set_change::Change;
use metrom_aptos_indexer_sdk::traits::ProcessableTransaction;
use metrom_commons::types::address::Address;

use crate::{ObjectCoreData, batch_db::BatchDb, cache::Cache};

pub async fn handle_state_changes(
    chain_id: i32,
    db: &mut BatchDb,
    cache: &mut Cache,
    transaction: &ProcessableTransaction,
) -> anyhow::Result<()> {
    for (i, change) in transaction.changes.iter().enumerate() {
        if let Some(ref change) = change.change
            && let Change::WriteResource(write) = change
            && write.type_str == "0x1::object::ObjectCore"
        {
            let object_id: Address = write.address.parse().with_context(|| {
                format!(
                    "Could not deserialize state change object id in transaction with version {} at index {}",
                    transaction.version, i
                )
            })?;
            let data: ObjectCoreData = serde_json::from_str(&write.data).with_context(|| format!(
                "Could not deserialize object core change set data in transaction with version {} at index {}",
                transaction.version,
                i
            ))?;

            if let Some(position) = db.get_position(cache, chain_id, object_id).await? {
                position.update_owner(data.owner.0);
            }
        }
    }

    Ok(())
}
