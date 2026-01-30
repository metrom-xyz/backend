use metrom_commons::types::address::Address;

use crate::batch_db::BatchDb;

impl BatchDb {
    #[allow(clippy::too_many_arguments)]
    pub async fn create_vault(
        &mut self,
        chain_id: i32,
        id: Address,
        pool: Address,
    ) -> anyhow::Result<()> {
        self.client
            .execute(
                "INSERT INTO vaults(chain_id, id, pool)
                VALUES ($1, $2, $3)
                ON CONFLICT DO NOTHING",
                &[&chain_id, &id, &pool],
            )
            .await?;

        Ok(())
    }
}
