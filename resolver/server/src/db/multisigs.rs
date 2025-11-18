use std::collections::HashMap;

use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

impl Db {
    pub async fn read_multisigs(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: Vec<Address>,
    ) -> anyhow::Result<HashMap<Address, bool>> {
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT address FROM multisigs WHERE address = ANY($3::BYTEA[])",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        let mut multisigs: HashMap<Address, bool> = HashMap::new();
        for row in rows {
            multisigs.insert(row.try_get("address")?, true);
        }

        Ok(multisigs)
    }

    pub async fn write_multisigs(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: Vec<Address>,
    ) -> anyhow::Result<u64> {
        Ok(self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO multisigs(chain_type, chain_id, address)
                SELECT $1, $2, address FROM UNNEST($3::BYTEA[]) AS t(address)
                ON CONFLICT (chain_type, chain_id, address) DO NOTHING",
                &[&chain_type, &chain_id, &addresses],
            )
            .await?)
    }
}
