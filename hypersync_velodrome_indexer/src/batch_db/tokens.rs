use std::collections::HashSet;

use anyhow::Context;
use metrom_chain_adapter_client::ChainAdapterClient;
use metrom_commons::types::address::Address;

use super::BatchDb;

impl BatchDb {
    pub async fn ensure_tokens_exist(
        &self,
        chain_adapter_client: &ChainAdapterClient,
        addresses: Vec<Address>,
    ) -> anyhow::Result<()> {
        if addresses.is_empty() {
            return Ok(());
        }

        let rows = self
            .client
            .query(
                "SELECT UNNEST($2::BYTEA[]) AS \"address\"
                EXCEPT
                SELECT \"address\" FROM tokens WHERE chain_id = $1",
                &[&self.chain_id, &addresses],
            )
            .await
            .context("Could not select missing token addresses")?;

        let mut missing: HashSet<Address> = HashSet::new();
        for row in rows {
            missing.insert(row.try_get("address")?);
        }
        if missing.is_empty() {
            return Ok(());
        }

        let metadata = chain_adapter_client
            .fetch_tokens_metadata(missing.clone())
            .await
            .with_context(|| format!("Could not fetch token metadata for {missing:?}"))?;

        let mut ids = Vec::with_capacity(metadata.len());
        let mut symbols = Vec::with_capacity(metadata.len());
        let mut names = Vec::with_capacity(metadata.len());
        let mut decimals = Vec::with_capacity(metadata.len());
        for (address, meta) in metadata {
            ids.push(address);
            symbols.push(meta.symbol);
            names.push(meta.name);
            decimals.push(meta.decimals);
        }

        self.client
            .execute(
                "INSERT INTO tokens(chain_id, \"address\", symbol, \"name\", decimals)
                SELECT $1, \"address\", symbol, \"name\", decimals
                FROM UNNEST($2::BYTEA[], $3::VARCHAR[], $4::VARCHAR[], $5::INTEGER[])
                    AS t(\"address\", symbol, \"name\", decimals)
                ON CONFLICT DO NOTHING",
                &[&self.chain_id, &ids, &symbols, &names, &decimals],
            )
            .await
            .context("Could not insert tokens")?;

        Ok(())
    }
}
