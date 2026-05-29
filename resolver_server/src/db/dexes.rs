use std::collections::HashMap;

use metrom_commons::{clients::coingecko::OnchainDex, types::chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

impl Db {
    pub async fn read_dex_names(
        &self,
        chain_type: ChainType,
        chain_id: i32,
    ) -> anyhow::Result<HashMap<String, String>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT dex_id, name FROM dexes WHERE chain_type = $1 AND chain_id = $2",
                &[(&chain_type, Type::VARCHAR), (&chain_id, Type::INT4)],
            )
            .await?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            out.insert(row.try_get("dex_id")?, row.try_get("name")?);
        }
        Ok(out)
    }

    pub async fn write_dexes(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        dexes: Vec<OnchainDex>,
    ) -> anyhow::Result<u64> {
        if dexes.is_empty() {
            return Ok(0);
        }

        let mut ids = Vec::with_capacity(dexes.len());
        let mut names = Vec::with_capacity(dexes.len());
        for dex in dexes {
            ids.push(dex.id);
            names.push(dex.name);
        }

        Ok(self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO dexes(chain_type, chain_id, dex_id, name)
                SELECT $1, $2, dex_id, name
                FROM UNNEST($3::TEXT[], $4::TEXT[])
                AS t(dex_id, name)
                ON CONFLICT (chain_type, chain_id, dex_id) DO UPDATE SET name = EXCLUDED.name",
                &[&chain_type, &chain_id, &ids, &names],
            )
            .await?)
    }
}
