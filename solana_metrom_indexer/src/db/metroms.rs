use anyhow::Context;
use carbon_core::transaction::TransactionMetadata;
use metrom_commons::types::address::Address;

use super::BatchDb;

impl BatchDb {
    pub async fn insert_metrom(
        &self,
        chain_id: i32,
        transaction: &TransactionMetadata,
        address: Address,
        fee: u32,
    ) -> anyhow::Result<()> {
        self.insert_transaction(chain_id, transaction)
            .await
            .context("Could not insert transaction entity in the database")?;

        let fee: i32 = fee.try_into().context("Fee overflows i32")?;
        self.0
            .execute(
                "INSERT INTO metroms(chain_id, \"address\", transaction_hash, fee)
                VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
                &[&chain_id, &address, &transaction.signature.as_ref(), &fee],
            )
            .await?;
        Ok(())
    }

    pub async fn get_metrom_fee(&self, chain_id: i32) -> anyhow::Result<i32> {
        let row = self
            .0
            .query_one("SELECT fee FROM metroms WHERE chain_id = $1", &[&chain_id])
            .await?;

        Ok(row.try_get("fee")?)
    }
}
