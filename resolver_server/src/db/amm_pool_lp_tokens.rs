use std::collections::{HashMap, HashSet};

use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_resolver_commons::LpTokenExtension;
use tokio_postgres::types::Type;

use super::Db;

pub struct AmmPoolLpTokenInsert {
    pub address: Address,
    pub dex_id: String,
    pub base_token_symbol: String,
    pub quote_token_symbol: String,
}

impl Db {
    pub async fn read_amm_pool_lp_token_extensions(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, LpTokenExtension>> {
        if addresses.is_empty() {
            return Ok(HashMap::new());
        }

        let addresses: Vec<&Address> = addresses.iter().collect();
        let rows = self
            .0
            .get()
            .await?
            .query_typed(
                "SELECT
                    lp.address,
                    lp.dex_id,
                    lp.base_token_symbol,
                    lp.quote_token_symbol,
                    d.name AS dex_name
                FROM amm_pool_lp_tokens lp
                    LEFT JOIN dexes d ON d.chain_type = lp.chain_type
                        AND d.chain_id = lp.chain_id
                        AND d.dex_id = lp.dex_id
                WHERE lp.chain_type = $1
                    AND lp.chain_id = $2
                    AND lp.address IN (SELECT UNNEST($3::BYTEA[]))",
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
            let dex_id: String = row.try_get("dex_id")?;
            let dex_name: Option<String> = row.try_get("dex_name")?;
            out.insert(
                address,
                LpTokenExtension {
                    dex_name: dex_name.unwrap_or_else(|| dex_id.clone()),
                    dex_id,
                    base_token_symbol: row.try_get("base_token_symbol")?,
                    quote_token_symbol: row.try_get("quote_token_symbol")?,
                },
            );
        }

        Ok(out)
    }

    pub async fn write_amm_pool_lp_tokens(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        rows: Vec<AmmPoolLpTokenInsert>,
    ) -> anyhow::Result<u64> {
        if rows.is_empty() {
            return Ok(0);
        }

        let mut addresses = Vec::with_capacity(rows.len());
        let mut dex_ids = Vec::with_capacity(rows.len());
        let mut base_symbols = Vec::with_capacity(rows.len());
        let mut quote_symbols = Vec::with_capacity(rows.len());
        for row in rows {
            addresses.push(row.address);
            dex_ids.push(row.dex_id);
            base_symbols.push(row.base_token_symbol);
            quote_symbols.push(row.quote_token_symbol);
        }

        Ok(self
            .0
            .get()
            .await?
            .execute(
                "INSERT INTO amm_pool_lp_tokens(
                    chain_type,
                    chain_id,
                    address,
                    dex_id,
                    base_token_symbol,
                    quote_token_symbol
                )
                SELECT $1, $2, address, dex_id, base_token_symbol, quote_token_symbol
                FROM UNNEST($3::BYTEA[], $4::TEXT[], $5::TEXT[], $6::TEXT[])
                AS t(address, dex_id, base_token_symbol, quote_token_symbol)
                ON CONFLICT (chain_type, chain_id, address) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &addresses,
                    &dex_ids,
                    &base_symbols,
                    &quote_symbols,
                ],
            )
            .await?)
    }
}
