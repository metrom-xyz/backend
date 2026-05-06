use std::collections::HashMap;

use metrom_commons::types::{address::Address, chain_type::ChainType};
use tokio_postgres::types::Type;

use super::Db;

impl Db {
    /// Returns the subset of `addresses` already known to be contracts, mapped
    /// to their cached `is_multisig` flag. Addresses not in the result are
    /// either EOAs or contracts we haven't classified yet — the caller decides
    /// how to disambiguate (typically via the chain adapter).
    pub async fn read_contract_addresses(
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
                "SELECT \"address\", is_multisig
                FROM contract_addresses
                WHERE chain_type = $1 AND chain_id = $2 AND \"address\" = ANY($3::BYTEA[])",
                &[
                    (&chain_type, Type::VARCHAR),
                    (&chain_id, Type::INT4),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        let mut out = HashMap::with_capacity(rows.len());
        for row in rows {
            out.insert(row.try_get("address")?, row.try_get("is_multisig")?);
        }

        Ok(out)
    }

    /// Persist newly-classified contracts. EOAs are intentionally never
    /// written: they can flip to contracts via CREATE2, so a `false` cache
    /// entry would silently rot.
    pub async fn write_contract_addresses(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        contracts: HashMap<Address, bool>,
    ) -> anyhow::Result<u64> {
        if contracts.is_empty() {
            return Ok(0);
        }

        let mut addresses = Vec::with_capacity(contracts.len());
        let mut is_multisig_flags = Vec::with_capacity(contracts.len());
        for (address, is_multisig) in contracts {
            addresses.push(address);
            is_multisig_flags.push(is_multisig);
        }

        Ok(self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO contract_addresses(chain_type, chain_id, \"address\", is_multisig)
                SELECT $1, $2, address, is_multisig
                FROM UNNEST($3::BYTEA[], $4::BOOL[]) AS t(address, is_multisig)
                ON CONFLICT (chain_type, chain_id, \"address\") DO UPDATE SET
                    is_multisig = EXCLUDED.is_multisig",
                &[&chain_type, &chain_id, &addresses, &is_multisig_flags],
            )
            .await?)
    }
}
