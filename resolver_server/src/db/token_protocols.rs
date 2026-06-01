use std::collections::{HashMap, HashSet};

use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

impl Db {
    pub async fn read_token_protocols(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, String>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let addresses: Vec<&Address> = addresses.iter().collect();
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT address, slug
                FROM token_protocols
                WHERE chain_type = $1
                    AND chain_id = $2
                    AND address IN (SELECT UNNEST($3::BYTEA[]))",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            let address: Address = row.try_get("address")?;
            out.insert(address, row.try_get("slug")?);
        }

        Ok(out)
    }
}
