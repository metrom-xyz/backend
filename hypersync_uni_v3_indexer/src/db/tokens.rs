use std::collections::HashSet;

use anyhow::Context;
use metrom_commons::types::address::Address;
use tokio_postgres::types::Type;

use super::AtomicDb;

impl AtomicDb {
    pub async fn ensure_tokens_exist(&self, addresses: Vec<Address>) -> anyhow::Result<bool> {
        let rows = self
            .db_client
            .query_typed(
                "SELECT UNNEST($2::BYTEA[]) AS \"address\"
                EXCEPT
                SELECT \"address\" FROM tokens WHERE chain_id = $1",
                &[
                    (&self.chain_id, Type::INT4),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .await?;

        let mut non_existing_addresses = HashSet::new();
        for row in rows {
            non_existing_addresses.insert(row.try_get("address")?);
        }

        if non_existing_addresses.is_empty() {
            return Ok(true);
        }

        let mut tokens = self.chain_adapter_client
            .fetch_tokens_metadata(non_existing_addresses.clone())
            .await
            .with_context(|| {
                format!(
                    "Could not fetch tokens metadata from adapter for addresses {non_existing_addresses:?}"
                )
            })?;

        #[derive(Default)]
        struct InsertTokensParams {
            pub ids: Vec<Address>,
            pub symbols: Vec<String>,
            pub names: Vec<String>,
            pub decimals: Vec<i32>,
        }

        let mut params = InsertTokensParams::default();
        for address in non_existing_addresses {
            if let Some(mut token) = tokens.remove(&address) {
                token.symbol.truncate(32);
                token.name.truncate(32);

                params.ids.push(address);
                params.symbols.push(token.symbol);
                params.names.push(token.name);
                params.decimals.push(token.decimals);
            } else {
                return Ok(false);
            }
        }

        self.db_client
            .execute(
                "INSERT INTO tokens(
                    chain_id,
                    \"address\",
                    symbol,
                    \"name\",
                    decimals
                )
                SELECT
                    $1,
                    \"address\",
                    symbol,
                    \"name\",
                    decimals
                FROM UNNEST (
                    $2::BYTEA[],
                    $3::VARCHAR[],
                    $4::VARCHAR[],
                    $5::INTEGER[]
                ) as t(
                    \"address\",
                    symbol,
                    \"name\",
                    decimals
                ) ON CONFLICT DO NOTHING",
                &[
                    &self.chain_id,
                    &params.ids,
                    &params.symbols,
                    &params.names,
                    &params.decimals,
                ],
            )
            .await
            .context("Could not insert tokens in the database")?;

        Ok(true)
    }
}
