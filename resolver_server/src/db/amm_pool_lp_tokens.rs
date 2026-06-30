use std::collections::{HashMap, HashSet};

use metrom_commons::types::{address::Address, chain_type::ChainType};
use metrom_resolver_commons::LpTokenDetails;
use tokio_postgres::types::Type;

use super::Db;

pub struct AmmPoolLpTokenInsert {
    pub address: Address,
    pub dex: String,
    pub base_token_address: Address,
    pub base_token_symbol: String,
    pub quote_token_address: Address,
    pub quote_token_symbol: String,
}

impl Db {
    pub async fn read_amm_pool_lp_token_details(
        &self,
        chain_type: ChainType,
        chain_id: i32,
        addresses: &HashSet<Address>,
    ) -> anyhow::Result<HashMap<Address, LpTokenDetails>> {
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
                    address,
                    dex,
                    base_token_address,
                    base_token_symbol,
                    quote_token_address,
                    quote_token_symbol
                FROM amm_pool_lp_tokens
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
            out.insert(
                address,
                LpTokenDetails {
                    dex: row.try_get("dex")?,
                    base_token_address: row.try_get("base_token_address")?,
                    base_token_symbol: row.try_get("base_token_symbol")?,
                    quote_token_address: row.try_get("quote_token_address")?,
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
        let mut dexes = Vec::with_capacity(rows.len());
        let mut base_addresses = Vec::with_capacity(rows.len());
        let mut base_symbols = Vec::with_capacity(rows.len());
        let mut quote_addresses = Vec::with_capacity(rows.len());
        let mut quote_symbols = Vec::with_capacity(rows.len());
        for row in rows {
            addresses.push(row.address);
            dexes.push(row.dex);
            base_addresses.push(row.base_token_address);
            base_symbols.push(row.base_token_symbol);
            quote_addresses.push(row.quote_token_address);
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
                    dex,
                    base_token_address,
                    base_token_symbol,
                    quote_token_address,
                    quote_token_symbol
                )
                SELECT $1, $2, address, dex, base_token_address, base_token_symbol, quote_token_address, quote_token_symbol
                FROM UNNEST($3::BYTEA[], $4::TEXT[], $5::BYTEA[], $6::TEXT[], $7::BYTEA[], $8::TEXT[])
                AS t(address, dex, base_token_address, base_token_symbol, quote_token_address, quote_token_symbol)
                ON CONFLICT (chain_type, chain_id, address) DO NOTHING",
                &[
                    &chain_type,
                    &chain_id,
                    &addresses,
                    &dexes,
                    &base_addresses,
                    &base_symbols,
                    &quote_addresses,
                    &quote_symbols,
                ],
            )
            .await?)
    }
}
