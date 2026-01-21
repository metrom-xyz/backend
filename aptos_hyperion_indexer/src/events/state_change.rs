use anyhow::Context;
use metrom_aptos_indexer_sdk::{
    aptos_indexer_processor_sdk::aptos_protos::transaction::v1::write_set_change::Change,
    traits::ProcessableTransaction,
};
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

            if cache.is_position_id(&object_id) {
                let position = db
                    .get_position_or_throw(cache, chain_id, object_id)
                    .await
                    .with_context(|| format!(
                        "Could not get position with id {object_id} in chain with id {chain_id} while processing a state change")
                    )?;
                position.update_owner(data.owner.0);
            }
        }
    }

    Ok(())
}
