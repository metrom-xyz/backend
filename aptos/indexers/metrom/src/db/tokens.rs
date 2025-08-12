use std::collections::HashSet;

use anyhow::Context;
use metrom_commons::types::address::Address;
use tokio_postgres::types::Type;
use tracing::Instrument;

use super::Db;

impl Db {
    pub async fn ensure_tokens_exist(&self, addresses: Vec<Address>) -> anyhow::Result<()> {
        let rows = self
            .pool
            .get()
            .in_current_span()
            .await?
            .query_typed(
                "SELECT UNNEST($2::BYTEA[]) AS \"address\"
                EXCEPT
                SELECT \"address\" FROM tokens WHERE chain_id = $1",
                &[
                    (&self.chain_id, Type::INT4),
                    (&addresses, Type::BYTEA_ARRAY),
                ],
            )
            .in_current_span()
            .await?;

        let mut non_existing_addresses = HashSet::new();
        for row in rows {
            non_existing_addresses.insert(row.try_get("address")?);
        }

        if non_existing_addresses.is_empty() {
            return Ok(());
        }

        let resolved_tokens = self
            .chain_adapter_client
            .fetch_tokens_metadata(non_existing_addresses.clone())
            .await
            .with_context(|| {
                format!(
                    "Could not fetch tokens metadata from adapter for addresses {:?}",
                    non_existing_addresses
                )
            })?;

        struct InsertTokensParams {
            pub ids: Vec<Address>,
            pub symbols: Vec<String>,
            pub names: Vec<String>,
            pub decimals: Vec<i32>,
        }

        let InsertTokensParams {
            ids,
            symbols,
            names,
            decimals,
        } = resolved_tokens.into_iter().fold(
            InsertTokensParams {
                ids: vec![],
                symbols: vec![],
                names: vec![],
                decimals: vec![],
            },
            |mut acc, (address, metadata)| {
                acc.ids.push(address);
                acc.symbols.push(metadata.symbol);
                acc.names.push(metadata.name);
                acc.decimals.push(metadata.decimals);
                acc
            },
        );

        self.pool
            .get()
            .in_current_span()
            .await?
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
                &[&self.chain_id, &ids, &symbols, &names, &decimals],
            )
            .await
            .context("Could not insert tokens in the datdabase")?;

        Ok(())
    }
}
